//! W782: local taste model. Nothing leaves the machine.

use crate::model::{Item, ItemKind};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Signal {
    /// Watched to the end.
    Completed,
    Favourited,
    /// Stopped early (abandoned).
    Abandoned,
}

impl Signal {
    fn weight(self) -> f64 {
        match self {
            Self::Completed => 1.0,
            Self::Favourited => 2.0,
            Self::Abandoned => -0.5,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PlayEvent {
    pub item: Item,
    pub signal: Signal,
    /// Unix seconds.
    pub at: i64,
}

/// Half-life of a signal, in days.
pub const HALF_LIFE_DAYS: f64 = 60.0;

fn decay(age_secs: i64) -> f64 {
    0.5f64.powf((age_secs.max(0) as f64 / 86_400.0) / HALF_LIFE_DAYS)
}

fn features(it: &Item) -> Vec<(String, f64)> {
    let mut f = Vec::new();
    for g in &it.genres {
        f.push((format!("g:{}", g.to_lowercase()), 1.0));
    }
    for s in &it.studios {
        f.push((format!("s:{}", s.to_lowercase()), 0.6));
    }
    // Directors and the top-billed cast say a lot; extras do not.
    for p in it.people.iter().filter(|p| p.kind == "Director").take(2) {
        f.push((format!("p:{}", p.name.to_lowercase()), 0.8));
    }
    for p in it.people.iter().filter(|p| p.kind == "Actor").take(3) {
        f.push((format!("p:{}", p.name.to_lowercase()), 0.4));
    }
    if let Some(y) = it.year {
        f.push((format!("d:{}", y / 10 * 10), 0.3));
    }
    f
}

#[derive(Debug, Default, Clone)]
pub struct Taste {
    weights: HashMap<String, f64>,
    seen: HashSet<String>,
}

impl Taste {
    pub fn build(events: &[PlayEvent], now: i64) -> Self {
        let mut t = Taste::default();
        for e in events {
            t.seen.insert(e.item.id.clone());
            let w = e.signal.weight() * decay(now - e.at);
            for (k, fw) in features(&e.item) {
                *t.weights.entry(k).or_insert(0.0) += w * fw;
            }
        }
        t
    }

    pub fn is_empty(&self) -> bool {
        self.weights.is_empty()
    }

    /// Cosine similarity between the taste vector and the item's features.
    pub fn score(&self, it: &Item) -> f64 {
        let f = features(it);
        let dot: f64 = f.iter().map(|(k, w)| self.weights.get(k).copied().unwrap_or(0.0) * w).sum();
        let nf = f.iter().map(|(_, w)| w * w).sum::<f64>().sqrt();
        let nt = self.weights.values().map(|w| w * w).sum::<f64>().sqrt();
        if nf == 0.0 || nt == 0.0 {
            return 0.0;
        }
        dot / (nf * nt)
    }

    /// Top unseen candidates. A small rating prior breaks ties and lifts good titles when
    /// the taste vector is thin; it never outweighs a genuine taste match.
    pub fn recommend(&self, candidates: &[Item], limit: usize) -> Vec<Item> {
        let mut scored: Vec<(f64, &Item)> = candidates
            .iter()
            .filter(|c| c.kind.is_playable() || c.kind == ItemKind::Series)
            .filter(|c| !c.played && !self.seen.contains(&c.id))
            .map(|c| (self.score(c) + c.community_rating.unwrap_or(0.0) as f64 / 100.0, c))
            .collect();
        scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal).then_with(|| a.1.title.cmp(&b.1.title)));
        scored.into_iter().take(limit).map(|(_, c)| c.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn it(id: &str, genres: &[&str], year: i32) -> Item {
        Item { id: id.into(), kind: ItemKind::Movie, title: id.into(), genres: genres.iter().map(|s| s.to_string()).collect(), year: Some(year), ..Default::default() }
    }
    fn ev(item: Item, signal: Signal, at: i64) -> PlayEvent {
        PlayEvent { item, signal, at }
    }
    const NOW: i64 = 1_800_000_000;

    #[test]
    fn watching_scifi_recommends_scifi_and_seen_and_played_items_are_never_recommended() {
        // Merged from `watching_scifi_recommends_scifi` and `seen_and_played_items_are_never_recommended`; each runs in its own closure.
        (|| {
        let t = Taste::build(&[ev(it("a", &["Sci-Fi"], 2010), Signal::Completed, NOW), ev(it("b", &["Sci-Fi", "Action"], 2012), Signal::Completed, NOW)], NOW);
        let rec = t.recommend(&[it("rom", &["Romance"], 2011), it("sf", &["Sci-Fi"], 2013), it("war", &["War"], 2011)], 3);
        assert_eq!(rec[0].id, "sf");
    })();
        (|| {
        let seen = it("a", &["Sci-Fi"], 2010);
        let t = Taste::build(&[ev(seen.clone(), Signal::Completed, NOW)], NOW);
        let mut watched = it("w", &["Sci-Fi"], 2010);
        watched.played = true;
        let rec = t.recommend(&[seen, watched, it("new", &["Sci-Fi"], 2010)], 10);
        assert_eq!(rec.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), vec!["new"]);
    })();
    }

    #[test]
    fn favourites_outweigh_completions_and_abandoning_hurts_and_old_signals_fade() {
        // Merged from `favourites_outweigh_completions_and_abandoning_hurts` and `old_signals_fade`; each runs in its own closure.
        (|| {
        let t = Taste::build(&[
            ev(it("f", &["Comedy"], 2000), Signal::Favourited, NOW),
            ev(it("c", &["Drama"], 2000), Signal::Completed, NOW),
            ev(it("x", &["Horror"], 2000), Signal::Abandoned, NOW),
        ], NOW);
        assert!(t.score(&it("n1", &["Comedy"], 2000)) > t.score(&it("n2", &["Drama"], 2000)));
        assert!(t.score(&it("n3", &["Horror"], 2000)) < 0.0, "abandoned genre scores negative");
    })();
        (|| {
        let old = NOW - 400 * 86_400;
        let t = Taste::build(&[ev(it("old", &["Western"], 1970), Signal::Completed, old), ev(it("new", &["Sci-Fi"], 2020), Signal::Completed, NOW)], NOW);
        assert!(t.score(&it("a", &["Sci-Fi"], 2020)) > 5.0 * t.score(&it("b", &["Western"], 1970)).abs());
        assert!((decay(60 * 86_400) - 0.5).abs() < 1e-9, "half-life");
    })();
    }

    #[test]
    fn people_count_and_empty_history_falls_back_to_rating() {
        use crate::model::Person;
        let mut a = it("a", &[], 2000);
        a.people = vec![Person { name: "Dir X".into(), kind: "Director".into(), ..Default::default() }];
        let mut b = it("b", &["Drama"], 2000);
        b.people = a.people.clone();
        let t = Taste::build(&[ev(a, Signal::Completed, NOW)], NOW);
        assert!(t.score(&b) > 0.0, "same director");
        let empty = Taste::build(&[], NOW);
        assert!(empty.is_empty() && empty.score(&b) == 0.0);
        let mut hi = it("hi", &[], 2000);
        hi.community_rating = Some(9.0);
        let mut lo = it("lo", &[], 2000);
        lo.community_rating = Some(4.0);
        assert_eq!(empty.recommend(&[lo, hi], 1)[0].id, "hi", "no history: rating prior decides");
    }
}
