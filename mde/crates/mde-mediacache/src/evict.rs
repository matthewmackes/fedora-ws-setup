//! Filling the disk and making room (W1184). The cache may use up to a **fill target** (default 90 %) of a
//! volume, but never so much that free space drops under a **reserve** (the larger of 15 GiB or 5 %), so the OS,
//! updates and snapshots always have room. Above the budget, items are evicted in a fixed order:
//!
//! 1. speculative prefetches before anything the viewer asked for,
//! 2. finished (watched or listened) before unplayed,
//! 3. less valuable classes before more valuable ones, 4. the one not touched for longest first.
//!
//! Pinned items ("Keep on box") are never evicted, even if that leaves the cache over budget.

use crate::GIB;

/// How an item got into the cache, least to most valuable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Class {
    /// Fetched speculatively.
    Auto,
    /// Played recently (kept for instant replays).
    Played,
    /// Recently added to the library.
    Recent,
    /// The next episodes of a series in progress, or the next albums.
    NextUp,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub key: String,
    pub size: u64,
    pub class: Class,
    /// "Keep on box": never evicted.
    pub pinned: bool,
    /// Watched to the end or listened through.
    pub finished: bool,
    /// Last played or, if never, when it was added (ms). Smaller = older.
    pub touched_ms: u64,
}

/// Free space to keep for the system: the larger of 15 GiB and 5 % of the volume.
pub fn reserve_bytes(total: u64) -> u64 {
    (15 * GIB).max(total / 20)
}

/// The most the cache may occupy on a volume. `cache_used` is what it holds now, `free` the volume's free space,
/// `fill_pct` the target (clamped to 10..=95).
pub fn budget(total: u64, free: u64, cache_used: u64, fill_pct: u8) -> u64 {
    let pct = fill_pct.clamp(10, 95) as u64;
    let by_target = total / 100 * pct;
    // Space the cache could occupy if it used everything free except the reserve.
    let by_reserve = (cache_used + free).saturating_sub(reserve_bytes(total));
    by_target.min(by_reserve)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// Keys to delete, in the order to delete them.
    pub evict: Vec<String>,
    /// Bytes still over the budget after evicting everything allowed (pinned items alone exceed it).
    pub still_over: u64,
}

/// Which items to delete so that what is left fits in `budget`.
pub fn plan(items: &[Item], budget: u64) -> Plan {
    let used: u64 = items.iter().map(|i| i.size).sum();
    if used <= budget {
        return Plan { evict: Vec::new(), still_over: 0 };
    }
    let mut candidates: Vec<&Item> = items.iter().filter(|i| !i.pinned).collect();
    // Sort key: Auto first, then finished before unplayed, then class, then oldest.
    candidates.sort_by_key(|i| (i.class != Class::Auto, !i.finished, i.class, i.touched_ms, i.key.clone()));
    let mut over = used - budget;
    let mut evict = Vec::new();
    for c in candidates {
        if over == 0 {
            break;
        }
        evict.push(c.key.clone());
        over = over.saturating_sub(c.size);
    }
    Plan { evict, still_over: over }
}

/// Bytes that must be freed right now so `need` bytes fit (an update or a snapshot needs space): the shortfall
/// beyond the reserve, never negative.
pub fn shortfall_for(free: u64, total: u64, need: u64) -> u64 {
    (need + reserve_bytes(total)).saturating_sub(free)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(key: &str, size: u64, class: Class, finished: bool, touched: u64) -> Item {
        Item { key: key.into(), size, class, pinned: false, finished, touched_ms: touched }
    }

    #[test]
    fn the_reserve_is_the_larger_of_15_gib_and_5_percent() {
        assert_eq!(reserve_bytes(100 * GIB), 15 * GIB);
        assert_eq!(reserve_bytes(1000 * GIB), 50 * GIB);
        assert_eq!(reserve_bytes(300 * GIB), 15 * GIB, "5 % of 300 GiB is exactly 15 GiB");
    }

    #[test]
    fn the_budget_honours_the_target_and_the_reserve_whichever_is_smaller() {
        // 1000 GiB volume, completely free: the 90 % target (900) is the limit; the reserve (50) would allow 950.
        assert_eq!(budget(1000 * GIB, 1000 * GIB, 0, 90), 900 * GIB);
        // 900 GiB free (the OS holds 100): the reserve is now the tighter limit, 900 - 50 = 850.
        assert_eq!(budget(1000 * GIB, 900 * GIB, 0, 90), 850 * GIB);
        // The OS has filled most of the disk: the reserve is the limit (free 80, reserve 50 -> 30 GiB for the cache).
        assert_eq!(budget(1000 * GIB, 80 * GIB, 0, 90), 30 * GIB);
        // The cache already holds 200 GiB of the free-ish space: it may keep what it has plus the slack.
        assert_eq!(budget(1000 * GIB, 80 * GIB, 200 * GIB, 90), 230 * GIB);
        // Free space under the reserve: nothing more may be cached.
        assert_eq!(budget(1000 * GIB, 40 * GIB, 0, 90), 0);
        // The target is clamped to a sane range.
        assert_eq!(budget(1000 * GIB, 1000 * GIB, 0, 200), 950 * GIB);
        assert_eq!(budget(1000 * GIB, 1000 * GIB, 0, 0), 100 * GIB);
    }

    #[test]
    fn nothing_is_evicted_while_within_budget() {
        let items = vec![item("a", 10, Class::Auto, true, 1)];
        assert_eq!(plan(&items, 10), Plan { evict: vec![], still_over: 0 });
    }

    #[test]
    fn speculative_first_then_finished_then_class_then_oldest() {
        let items = vec![
            item("next-up-unplayed", 10, Class::NextUp, false, 1),
            item("recent-finished", 10, Class::Recent, true, 5),
            item("played-finished-old", 10, Class::Played, true, 2),
            item("played-finished-new", 10, Class::Played, true, 9),
            item("auto-unplayed", 10, Class::Auto, false, 7),
        ];
        let p = plan(&items, 0);
        assert_eq!(p.evict, ["auto-unplayed", "played-finished-old", "played-finished-new", "recent-finished", "next-up-unplayed"]);
        assert_eq!(p.still_over, 0);
    }

    #[test]
    fn it_stops_as_soon_as_enough_room_is_made() {
        let items = vec![item("a", 40, Class::Auto, false, 1), item("b", 40, Class::Auto, false, 2), item("c", 40, Class::Auto, false, 3)];
        let p = plan(&items, 70); // 120 used, 50 over: a (40) is not enough, a+b (80) is.
        assert_eq!(p.evict, ["a", "b"]);
        assert_eq!(p.still_over, 0);
    }

    #[test]
    fn pinned_items_are_never_evicted_even_when_that_leaves_the_cache_over() {
        let mut keep = item("keep", 100, Class::NextUp, true, 1);
        keep.pinned = true;
        let items = vec![keep, item("auto", 30, Class::Auto, false, 2)];
        let p = plan(&items, 50);
        assert_eq!(p.evict, ["auto"]);
        // Used 130 against a budget of 50 is 80 over; evicting the 30 leaves 50 over: the pinned 100 minus the budget 50.
        assert_eq!(p.still_over, 50, "only the pinned item remains, 50 over budget");
    }

    #[test]
    fn an_update_that_needs_space_asks_only_for_the_shortfall() {
        // 500 GiB volume: reserve 25 GiB. Free is 30; an update needing 10 GiB leaves 20 < 25: free 5 more.
        assert_eq!(shortfall_for(30 * GIB, 500 * GIB, 10 * GIB), 5 * GIB);
        assert_eq!(shortfall_for(100 * GIB, 500 * GIB, 10 * GIB), 0);
    }
}
