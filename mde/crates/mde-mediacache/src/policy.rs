//! What to keep (W1183). Each smart-download policy proposes items ("wants"); this orders the proposals by how
//! much the viewer would miss them, applies each policy's limit, and fits them to the free budget. The policies:
//! Next up (the next episodes of a series in progress), Continue listening (the current and next albums, the
//! queue, liked tracks), Recently added, Podcasts (the latest of each subscribed show). "Keep on box" pins are
//! explicit and handled by the caller (they are never evicted); "Played recently" keeps what was just played.

use crate::evict::Class;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Policy {
    NextUp,
    ContinueListening,
    RecentlyAdded,
    Podcasts,
}

impl Policy {
    /// The cache class an item fetched by this policy gets (how it will be evicted later).
    pub fn class(self) -> Class {
        match self {
            Policy::NextUp | Policy::ContinueListening => Class::NextUp,
            Policy::RecentlyAdded => Class::Recent,
            Policy::Podcasts => Class::Auto,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Want {
    pub key: String,
    pub size: u64,
    pub policy: Policy,
    /// Position inside its policy (0 = most wanted: the very next episode).
    pub rank: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limits {
    pub next_up: usize,
    pub continue_listening: usize,
    pub recently_added: usize,
    pub podcasts: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { next_up: 9, continue_listening: 30, recently_added: 10, podcasts: 5 }
    }
}

impl Limits {
    fn for_policy(&self, p: Policy) -> usize {
        match p {
            Policy::NextUp => self.next_up,
            Policy::ContinueListening => self.continue_listening,
            Policy::RecentlyAdded => self.recently_added,
            Policy::Podcasts => self.podcasts,
        }
    }
}

/// What to fetch, most wanted first: policies in priority order, `rank` within a policy, each policy cut to its
/// limit, duplicates (the same key proposed twice) kept once by the higher-priority policy, and the total held
/// to `budget` bytes. An item too big for what is left is skipped and smaller ones after it still get a chance.
/// Keys in `already_cached` are not proposed again.
pub fn select(mut wants: Vec<Want>, limits: &Limits, budget: u64, already_cached: &[String]) -> Vec<Want> {
    wants.sort_by(|a, b| (a.policy, a.rank, &a.key).cmp(&(b.policy, b.rank, &b.key)));
    let mut taken: HashMap<Policy, usize> = HashMap::new();
    let mut seen: Vec<&str> = Vec::new();
    let mut left = budget;
    let mut out = Vec::new();
    for w in &wants {
        if already_cached.contains(&w.key) || seen.contains(&w.key.as_str()) {
            continue;
        }
        let n = taken.entry(w.policy).or_insert(0);
        if *n >= limits.for_policy(w.policy) || w.size > left {
            continue;
        }
        *n += 1;
        left -= w.size;
        seen.push(&w.key);
        out.push(w.clone());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn want(key: &str, size: u64, policy: Policy, rank: u32) -> Want {
        Want { key: key.into(), size, policy, rank }
    }

    #[test]
    fn next_up_beats_recent_which_beats_podcasts_and_rank_orders_within() {
        let picks = select(
            vec![want("pod", 1, Policy::Podcasts, 0), want("new", 1, Policy::RecentlyAdded, 0), want("ep2", 1, Policy::NextUp, 1), want("ep1", 1, Policy::NextUp, 0)],
            &Limits::default(),
            100,
            &[],
        );
        assert_eq!(picks.iter().map(|w| w.key.as_str()).collect::<Vec<_>>(), ["ep1", "ep2", "new", "pod"]);
    }

    #[test]
    fn each_policy_is_cut_to_its_limit() {
        let limits = Limits { next_up: 2, ..Limits::default() };
        let wants = (0..5).map(|i| want(&format!("e{i}"), 1, Policy::NextUp, i)).collect();
        let picks = select(wants, &limits, 100, &[]);
        assert_eq!(picks.len(), 2);
        assert_eq!(picks[1].key, "e1");
    }

    #[test]
    fn the_budget_holds_and_a_too_big_item_is_skipped_not_a_stop() {
        let picks = select(vec![want("huge", 90, Policy::NextUp, 0), want("a", 30, Policy::NextUp, 1), want("b", 30, Policy::NextUp, 2)], &Limits::default(), 70, &[]);
        assert_eq!(picks.iter().map(|w| w.key.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        assert!(picks.iter().map(|w| w.size).sum::<u64>() <= 70);
        assert!(select(vec![want("a", 1, Policy::NextUp, 0)], &Limits::default(), 0, &[]).is_empty());
    }

    #[test]
    fn what_is_already_cached_or_proposed_twice_is_taken_once() {
        let picks = select(
            vec![want("x", 1, Policy::RecentlyAdded, 0), want("x", 1, Policy::NextUp, 0), want("have", 1, Policy::NextUp, 1)],
            &Limits::default(),
            100,
            &["have".to_string()],
        );
        assert_eq!(picks.len(), 1);
        assert_eq!(picks[0].policy, Policy::NextUp, "the higher-priority policy owns the duplicate");
    }

    #[test]
    fn policies_map_to_eviction_classes() {
        assert_eq!(Policy::NextUp.class(), Class::NextUp);
        assert_eq!(Policy::RecentlyAdded.class(), Class::Recent);
        assert_eq!(Policy::Podcasts.class(), Class::Auto);
    }
}
