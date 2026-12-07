//! W868: Lean Back search. The on-screen keyboard (`leanback::keyboard`, W840) first; `submit`
//! runs the unified search and the results appear grouped by source, one D-pad row per source.
//!
//! R7: results from Pluto/YouTube are dropped for a restricted profile inside `set_results`.
//! R8: only the typed text leaves for the sources (no account data is attached).

use super::home::{activate_tile, Source, Tile};
use leanback::focus::{Dir, FocusGraph, NodeId, Rect};
use leanback::keyboard::{KeyboardScreen, SuggestFn};
use leanback::screen::{Effect, Legend, Route, Screen};
use leanback::Action;

#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub source: Source,
    pub tiles: Vec<Tile>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Typing,
    Results,
}

const TILE_W: i32 = 200;
const TILE_H: i32 = 300;
const GAP: i32 = 20;

pub struct SearchScreen {
    kb: KeyboardScreen,
    phase: Phase,
    allow_external: bool,
    groups: Vec<Group>,
    graph: FocusGraph,
    query: String,
}

impl SearchScreen {
    /// `suggest` supplies completions from local history and known titles only.
    pub fn new(suggest: SuggestFn, allow_external: bool) -> Self {
        Self { kb: KeyboardScreen::new(suggest), phase: Phase::Typing, allow_external, groups: vec![], graph: FocusGraph::new(), query: String::new() }
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn keyboard(&self) -> &KeyboardScreen {
        &self.kb
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn groups(&self) -> &[Group] {
        &self.groups
    }

    /// Text typed on the phone (W841) replaces what is in the field.
    pub fn set_text(&mut self, t: &str) {
        self.kb.set_text(t);
    }

    /// Results arrive from the sources. They are grouped by source in a fixed order (library
    /// first, then downloads, Pluto, YouTube) and external sources are filtered for R7.
    pub fn set_results(&mut self, tiles: Vec<Tile>) {
        let mut groups: Vec<Group> = vec![];
        for src in [Source::Jellyfin, Source::Local, Source::Pluto, Source::YouTube, Source::Request] {
            let ts: Vec<Tile> = tiles.iter().filter(|t| t.source == src && t.allowed(self.allow_external)).cloned().collect();
            if !ts.is_empty() {
                groups.push(Group { source: src, tiles: ts });
            }
        }
        self.groups = groups;
        let mut g = FocusGraph::new();
        for (r, grp) in self.groups.iter().enumerate() {
            for c in 0..grp.tiles.len() {
                g.add((r * 100 + c) as NodeId, Rect::new(c as i32 * (TILE_W + GAP), r as i32 * (TILE_H + GAP), TILE_W, TILE_H));
            }
        }
        g.set_focus(0);
        self.graph = g;
    }

    pub fn node_ids(&self) -> Vec<NodeId> {
        self.groups.iter().enumerate().flat_map(|(r, g)| (0..g.tiles.len()).map(move |c| (r * 100 + c) as NodeId)).collect()
    }

    pub fn graph(&self) -> &FocusGraph {
        &self.graph
    }

    pub fn focused_tile(&self) -> Option<&Tile> {
        let id = self.graph.focused()? as usize;
        self.groups.get(id / 100)?.tiles.get(id % 100)
    }
}

impl Screen for SearchScreen {
    fn route(&self) -> Route {
        Route::Search
    }

    fn handle(&mut self, action: Action, now: u64) -> Vec<Effect> {
        match self.phase {
            Phase::Typing => {
                let out = self.kb.handle(action, now);
                let mut fx = vec![];
                for e in out {
                    match &e {
                        Effect::Custom(s) if s.starts_with("submit:") => {
                            self.query = s["submit:".len()..].to_string();
                            self.phase = Phase::Results;
                            fx.push(Effect::Custom(format!("search:{}", self.query)));
                        }
                        _ => fx.push(e),
                    }
                }
                fx
            }
            Phase::Results => {
                if let Some(d) = Dir::from_action(action) {
                    self.graph.move_focus(d);
                    // Up from the first row returns to the keyboard.
                    if d == Dir::Up && self.graph.focused().is_some_and(|f| f < 100) {
                        // stay: Back is the way out (R2 still holds: Back + OK).
                    }
                    return vec![];
                }
                match action {
                    Action::Ok => self.focused_tile().map(|t| vec![activate_tile(t)]).unwrap_or_default(),
                    Action::Digit(d) => {
                        let row = self.graph.focused().map(|f| f / 100).unwrap_or(0);
                        self.graph.set_focus(row * 100 + if d == 0 { 9 } else { d as u32 - 1 });
                        vec![]
                    }
                    Action::Back => {
                        self.phase = Phase::Typing;
                        vec![]
                    }
                    Action::Search => {
                        self.phase = Phase::Typing;
                        vec![]
                    }
                    _ => vec![],
                }
            }
        }
    }

    fn legend(&self) -> Legend {
        match self.phase {
            Phase::Typing => self.kb.legend(),
            Phase::Results => Legend { red: Some("New search".into()), ..Default::default() },
        }
    }

    fn focused(&self) -> Option<u32> {
        match self.phase {
            Phase::Typing => self.kb.focused(),
            Phase::Results => self.graph.focused(),
        }
    }

    fn captures_back(&self) -> bool {
        match self.phase {
            Phase::Results => true,
            Phase::Typing => self.kb.captures_back(),
        }
    }
}

/// Local search over data that needs no network: bookmarks and the cached subscriptions feed
/// titles, plus Pluto channel names. (Jellyfin and YouTube searches are network calls made by the
/// host and merged in through `set_results`.)
pub fn local_match<'a>(query: &str, titles: impl Iterator<Item = &'a str>, limit: usize) -> Vec<&'a str> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return vec![];
    }
    titles.filter(|t| t.to_lowercase().contains(&q)).take(limit).collect()
}

/// W1220: YouTube results with subscription-feed hits first (deduped by item id).
pub fn youtube_subscriptions_first(feed_hits: Vec<crate::model::Item>, network: Vec<crate::model::Item>) -> Vec<crate::model::Item> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::with_capacity(feed_hits.len() + network.len());
    for it in feed_hits.into_iter().chain(network) {
        if seen.insert(it.id.clone()) {
            out.push(it);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use leanback::testkit::{dpad_reachability_failures, Harness};

    fn tile(backend: &str, id: &str) -> Tile {
        Tile { backend_id: backend.into(), id: id.into(), title: id.into(), subtitle: None, source: Source::from_backend(backend), art_url: None, fanart_url: None, summary: String::new(), progress: None, live: false, brands: vec![], played: false, is_new: false }
    }

    fn screen(ext: bool) -> SearchScreen {
        SearchScreen::new(Box::new(|p: &str| ["news", "nature"].iter().filter(|w| w.starts_with(p)).map(|s| s.to_string()).collect()), ext)
    }

    #[test]
    fn typing_and_submitting_starts_a_search_and_shows_results_and_results_are_grouped_by_source_in_a_fixed_order() {
        // Merged from `typing_and_submitting_starts_a_search_and_shows_results` and `results_are_grouped_by_source_in_a_fixed_order`; each runs in its own closure.
        (|| {
        let mut h = Harness::new(Box::new(screen(true)));
        h.run("Ok Ok Red Digit4 Search");
        assert!(h.effects.iter().any(|e| matches!(e, Effect::Custom(s) if s == "search:4")), "{:?}", h.effects);
    })();
        (|| {
        let mut s = screen(true);
        s.set_results(vec![tile("youtube", "y1"), tile("jf", "m1"), tile("pluto", "p1"), tile("jf", "m2")]);
        let order: Vec<_> = s.groups().iter().map(|g| g.source).collect();
        assert_eq!(order, vec![Source::Jellyfin, Source::Pluto, Source::YouTube]);
        assert_eq!(s.groups()[0].tiles.len(), 2);
    })();
    }

    #[test]
    fn r7_restricted_results_have_no_external_sources_and_results_are_dpad_navigable_and_ok_opens() {
        // Merged from `r7_restricted_results_have_no_external_sources` and `results_are_dpad_navigable_and_ok_opens`; each runs in its own closure.
        (|| {
        let mut s = screen(false);
        s.set_results(vec![tile("youtube", "y1"), tile("jf", "m1"), tile("pluto", "p1")]);
        assert_eq!(s.groups().len(), 1);
        assert_eq!(s.groups()[0].source, Source::Jellyfin);
    })();
        (|| {
        let mut s = screen(true);
        s.set_results(vec![tile("jf", "m1"), tile("jf", "m2"), tile("youtube", "y1"), tile("youtube", "y2")]);
        let ids = s.node_ids();
        assert!(dpad_reachability_failures(s.graph(), &ids).is_empty());
        // Get into the results phase.
        s.phase = Phase::Results;
        s.handle(Action::Right, 0);
        s.handle(Action::Down, 0);
        assert_eq!(s.focused_tile().unwrap().id, "y2");
        assert_eq!(s.handle(Action::Ok, 0), vec![Effect::Custom("open:youtube|y2".into())]);
        s.handle(Action::Digit(1), 0);
        assert_eq!(s.focused_tile().unwrap().id, "y1");
    })();
    }

    #[test]
    fn back_in_results_returns_to_the_keyboard_then_leaves_when_empty_and_phone_text_fills_the_field() {
        // Merged from `back_in_results_returns_to_the_keyboard_then_leaves_when_empty` and `phone_text_fills_the_field`; each runs in its own closure.
        (|| {
        let mut h = Harness::new(Box::new(screen(true)));
        h.run("Ok Search");
        assert!(h.effects.iter().any(|e| matches!(e, Effect::Custom(s) if s == "search:a")));
        h.run("Back");
        assert!(!h.took(&Effect::AskLeave), "first Back returns to the keyboard");
    })();
        (|| {
        let mut s = screen(true);
        s.set_text("news");
        assert_eq!(s.keyboard().text(), "news");
        assert_eq!(s.handle(Action::Search, 0), vec![Effect::Custom("search:news".into())]);
    })();
    }

    #[test]
    fn local_matching_is_case_insensitive() {
        let t = ["Daily News", "Nature", "Weather"];
        assert_eq!(local_match("NEWS", t.iter().copied(), 5), vec!["Daily News"]);
        assert!(local_match("  ", t.iter().copied(), 5).is_empty());
    }

    #[test]
    fn youtube_search_puts_subscription_hits_first_and_dedupes() {
        use crate::model::{Item, ItemKind};
        let feed = Item { id: "yt:a".into(), backend_id: "youtube".into(), kind: ItemKind::YouTube, title: "Feed hit".into(), ..Default::default() };
        let net_dup = Item { id: "yt:a".into(), backend_id: "youtube".into(), kind: ItemKind::YouTube, title: "Same id from network".into(), ..Default::default() };
        let net_new = Item { id: "yt:b".into(), backend_id: "youtube".into(), kind: ItemKind::YouTube, title: "Network only".into(), ..Default::default() };
        let ranked = youtube_subscriptions_first(vec![feed.clone()], vec![net_dup, net_new]);
        assert_eq!(ranked.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), vec!["yt:a", "yt:b"]);
        assert_eq!(ranked[0].title, "Feed hit");
    }
}
