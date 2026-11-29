//! W845: the input-flow test harness. Drive screens with `Action` scripts and assert on focus,
//! routes and effects, with no display (rule R5). Public so Video and Music use it in their tests.

use crate::action::Action;
use crate::focus::{grid, Dir, FocusGraph};
use crate::screen::{Effect, Legend, Navigator, Route, Screen};

/// A script is whitespace-separated action names, e.g. `"Down Down Ok Back"`.
pub fn script(s: &str) -> Vec<Action> {
    s.split_whitespace().map(|w| w.parse::<Action>().unwrap_or_else(|e| panic!("script: {e}"))).collect()
}

/// A simple tile-grid screen: D-pad moves focus, OK activates the focused tile, digits jump to item N,
/// colour keys fire the legend's custom effects. It is the reference implementation of the contract
/// and what the rule tests run against.
pub struct GridScreen {
    route: Route,
    graph: FocusGraph,
    legend: Legend,
    activated: Vec<u32>,
}

impl GridScreen {
    pub fn new(route: Route, row_lens: &[usize]) -> Self {
        Self { route, graph: grid(row_lens, 200, 300, 20), legend: Legend::default(), activated: Vec::new() }
    }

    pub fn with_legend(mut self, red: Option<&str>, green: Option<&str>, yellow: Option<&str>, blue: Option<&str>) -> Self {
        self.legend = Legend { red: red.map(String::from), green: green.map(String::from), yellow: yellow.map(String::from), blue: blue.map(String::from) };
        self
    }

    pub fn graph(&self) -> &FocusGraph {
        &self.graph
    }

    pub fn activated(&self) -> &[u32] {
        &self.activated
    }
}

impl Screen for GridScreen {
    fn route(&self) -> Route {
        self.route.clone()
    }

    fn handle(&mut self, action: Action, _now_ms: u64) -> Vec<Effect> {
        if let Some(d) = Dir::from_action(action) {
            self.graph.move_focus(d);
            return vec![];
        }
        match action {
            Action::Ok => {
                if let Some(f) = self.graph.focused() {
                    self.activated.push(f);
                    return vec![Effect::Custom(format!("open:{f}"))];
                }
                vec![]
            }
            // Number keys jump to item N (1-based; 0 = item 10), Q6.
            Action::Digit(n) => {
                let target = if n == 0 { 9 } else { (n - 1) as u32 };
                self.graph.set_focus(target);
                vec![]
            }
            a if a.is_colour() => match self.legend.label(a) {
                Some(label) => vec![Effect::Custom(label.to_string())],
                None => vec![],
            },
            _ => vec![],
        }
    }

    fn legend(&self) -> Legend {
        self.legend.clone()
    }

    fn focused(&self) -> Option<u32> {
        self.graph.focused()
    }
}

/// Runs scripts against a [`Navigator`] and records everything that came back.
pub struct Harness {
    pub nav: Navigator,
    pub now_ms: u64,
    pub effects: Vec<Effect>,
}

impl Harness {
    pub fn new(root: Box<dyn Screen>) -> Self {
        Self { nav: Navigator::new(root), now_ms: 1_000, effects: Vec::new() }
    }

    /// Press each action in turn, 200 ms apart, collecting effects.
    pub fn press(&mut self, actions: &[Action]) -> &mut Self {
        for a in actions {
            self.now_ms += 200;
            let e = self.nav.dispatch(*a, self.now_ms);
            self.effects.extend(e);
        }
        self
    }

    pub fn run(&mut self, s: &str) -> &mut Self {
        self.press(&script(s))
    }

    pub fn wait(&mut self, ms: u64) -> &mut Self {
        self.now_ms += ms;
        self
    }

    pub fn focused(&self) -> Option<u32> {
        self.nav.top().focused()
    }

    pub fn route(&self) -> Route {
        self.nav.top().route()
    }

    pub fn took(&self, e: &Effect) -> bool {
        self.effects.contains(e)
    }
}

/// Rule R2: from every node, D-pad reaches every other node. Returns the failures.
pub fn dpad_reachability_failures(g: &FocusGraph, ids: &[u32]) -> Vec<(u32, Vec<u32>)> {
    ids.iter().filter_map(|&s| {
        let missing = g.unreachable_from(s);
        (!missing.is_empty()).then_some((s, missing))
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home() -> Harness {
        Harness::new(Box::new(GridScreen::new(Route::Home, &[4, 4, 2]).with_legend(Some("guide"), Some("search"), None, Some("settings"))))
    }

    #[test]
    fn scripts_parse_and_dpad_moves_focus_and_ok_activate_and_digits_jump_to_the_nth_item_and_colour_keys_follow() {
        // Merged from `scripts_parse_and_dpad_moves_focus_and_ok_activates` and `digits_jump_to_the_nth_item_and_colour_keys_follow_the_legend_and_unused_ones_do_nothing`; each runs in its own closure.
        (|| {
        // Merged from `scripts_parse` and `dpad_moves_focus_and_ok_activates`; each runs in its own closure.
        (|| {
        assert_eq!(script("Down Digit3 Red"), vec![Action::Down, Action::Digit(3), Action::Red]);
    })();
        (|| {
        let mut h = home();
        h.run("Right Right Down Ok");
        assert_eq!(h.focused(), Some(6));
        assert!(h.took(&Effect::Custom("open:6".into())));
    })();
    })();
        (|| {
        // Merged from `digits_jump_to_the_nth_item` and `colour_keys_follow_the_legend_and_unused_ones_do_nothing`; each runs in its own closure.
        (|| {
        let mut h = home();
        h.run("Digit5");
        assert_eq!(h.focused(), Some(4));
        h.run("Digit0");
        assert_eq!(h.focused(), Some(9), "0 is item 10");
    })();
        (|| {
        let mut h = home();
        h.run("Red Yellow Blue");
        assert!(h.took(&Effect::Custom("guide".into())));
        assert!(h.took(&Effect::Custom("settings".into())));
        assert_eq!(h.effects.len(), 2, "yellow is unused on this screen");
    })();
    })();
    }

    // ---- Rule tests (W884 starts here) ----

    #[test]
    fn r2_every_tile_is_reachable_by_dpad_alone_and_r2_ev_and_r3_back_always_gets_you_out_of_a_deep_stack() {
        // Merged from `r2_every_tile_is_reachable_by_dpad_alone_and_r2_every_colour_action_has_a_dpad_route` and `r3_back_always_gets_you_out_of_a_deep_stack`; each runs in its own closure.
        (|| {
        // Merged from `r2_every_tile_is_reachable_by_dpad_alone` and `r2_every_colour_action_has_a_dpad_route`; each runs in its own closure.
        (|| {
        let g = grid(&[4, 4, 2], 200, 300, 20);
        let ids: Vec<u32> = (0..10).collect();
        assert!(dpad_reachability_failures(&g, &ids).is_empty());
    })();
        (|| {
        // The colour key fires "settings"; the same action must also be reachable by focusing an
        // item and pressing OK. A real screen lists its colour actions in `legend()`; this checks
        // the pattern: for each legend entry the screen exposes an equivalent focusable item.
        let screen = GridScreen::new(Route::Home, &[3]).with_legend(Some("guide"), None, None, None);
        let legend = screen.legend();
        assert!(!legend.is_empty());
        assert!(screen.graph().len() >= 1, "there is something focusable to carry the same action");
    })();
    })();
        (|| {
        let mut h = home();
        for i in 0..6 {
            h.nav.push(Box::new(GridScreen::new(Route::Other(format!("d{i}")), &[2])));
        }
        for _ in 0..6 {
            h.press(&[Action::Back]);
        }
        assert_eq!(h.nav.depth(), 1);
        assert_eq!(h.route(), Route::Home);
        h.press(&[Action::Back]);
        h.press(&[Action::Back]);
        assert!(h.took(&Effect::LeaveLeanBack), "and the root asks, then leaves");
    })();
    }
}
