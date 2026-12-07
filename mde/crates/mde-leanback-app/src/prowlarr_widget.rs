//! The Prowlarr popup: the same pattern as the Ring Cache popup ([`crate::cache_widget`]). It slides in at the upper right of every
//! screen when Prowlarr does something (a search, a grab, an indexer paused or back), shows how its indexers are doing, stays six
//! seconds after the last change, then slides out. Over full-screen video it stays hidden unless an indexer is failing. It never takes
//! focus, and it waits its turn while the Ring Cache popup is up (they share the corner).

use crate::cache_widget::{Inputs, Slide, WIDTH};
use crate::icons::{self, Icon};
use gtk::prelude::*;
use gtk4 as gtk;
use mde_media_core::arr::{IndexerInfo, ProwlarrSnapshot};

/// One indexer's two lines: its state, and what it has done.
pub fn indexer_lines(i: &IndexerInfo) -> (String, String, bool) {
    let (state, ok) = if !i.enabled {
        ("Off", false)
    } else if i.blocked_until.is_some() {
        ("Paused", false)
    } else if i.failed > 0 && i.failed * 2 >= i.queries.max(1) {
        ("Failing", false)
    } else {
        ("Ready", true)
    };
    let plural = |n: u64, w: &str| format!("{n} {w}{}", if n == 1 { "" } else { "s" });
    let mut facts = vec![plural(i.queries, "search").replace("searchs", "searches"), plural(i.grabs, "grab")];
    if i.avg_ms > 0 {
        facts.push(format!("{} ms", i.avg_ms));
    }
    (state.to_string(), facts.join("  \u{b7}  "), ok)
}

/// How much of the panel's bar is filled: the share of enabled indexers that are healthy.
pub fn health_share(s: &ProwlarrSnapshot) -> f64 {
    let enabled = s.indexers.iter().filter(|i| i.enabled).count();
    if enabled == 0 {
        return 0.0;
    }
    (enabled - s.failing().min(enabled)) as f64 / enabled as f64
}

pub struct ProwlarrWidget {
    revealer: gtk::Revealer,
    word: gtk::Label,
    health_fill: gtk::Box,
    lines: gtk::Box,
    latest: gtk::Label,
    slide: std::cell::RefCell<Slide>,
    shown_text: std::cell::RefCell<String>,
}

impl ProwlarrWidget {
    pub fn new() -> Self {
        let panel = gtk::Box::new(gtk::Orientation::Vertical, 4);
        panel.add_css_class("lb-cw");
        panel.set_size_request(WIDTH, -1);

        let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        head.append(&icons::picture(Icon::Search, 28, icons::ACCENT));
        let title = gtk::Label::new(Some("Prowlarr"));
        title.add_css_class("lb-cw-title");
        title.set_hexpand(true);
        title.set_xalign(0.0);
        let word = gtk::Label::new(Some("Resting"));
        word.add_css_class("lb-cw-word");
        head.append(&title);
        head.append(&word);
        panel.append(&head);

        let track = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        track.add_css_class("lb-cw-health-track");
        track.set_size_request(WIDTH - 36, 6);
        let health_fill = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        health_fill.add_css_class("lb-cw-health-fill");
        health_fill.set_halign(gtk::Align::Start);
        health_fill.set_size_request(0, 6);
        track.append(&health_fill);
        panel.append(&track);

        let k = |t: &str| {
            let l = gtk::Label::new(Some(t));
            l.add_css_class("lb-cw-kicker");
            l.set_xalign(0.0);
            l
        };
        panel.append(&k("INDEXERS"));
        let lines = gtk::Box::new(gtk::Orientation::Vertical, 2);
        panel.append(&lines);
        panel.append(&k("LATEST"));
        let latest = gtk::Label::new(None);
        latest.add_css_class("lb-cw-dim");
        latest.set_xalign(0.0);
        latest.set_wrap(true);
        latest.set_max_width_chars(34);
        panel.append(&latest);

        let revealer = gtk::Revealer::new();
        revealer.set_transition_type(gtk::RevealerTransitionType::SlideLeft);
        revealer.set_transition_duration(300);
        revealer.set_halign(gtk::Align::End);
        revealer.set_valign(gtk::Align::Start);
        revealer.set_can_target(false);
        revealer.set_child(Some(&panel));
        revealer.set_reveal_child(false);
        Self { revealer, word, health_fill, lines, latest, slide: Default::default(), shown_text: Default::default() }
    }

    pub fn widget(&self) -> &gtk::Revealer {
        &self.revealer
    }

    pub fn is_shown(&self) -> bool {
        self.revealer.reveals_child()
    }

    /// Decide and draw (about twice a second). `other_shown`: the Ring Cache popup is in the corner, so wait.
    pub fn update(&self, now_ms: u64, over_video: bool, other_shown: bool, snap: Option<&ProwlarrSnapshot>) {
        let Some(snap) = snap else {
            if self.revealer.reveals_child() {
                self.revealer.set_reveal_child(false);
            }
            return;
        };
        let inputs = Inputs { active: 0, signature: snap.signature(), low_disk: snap.failing() > 0, over_video, called: false };
        let show = self.slide.borrow_mut().visible(now_ms, inputs) && !other_shown;
        if show != self.revealer.reveals_child() {
            self.revealer.set_reveal_child(show);
        }
        if !show {
            return;
        }
        let text = format!("{snap:?}");
        if *self.shown_text.borrow() == text {
            return;
        }
        *self.shown_text.borrow_mut() = text;
        self.word.set_text(snap.word());
        self.health_fill.set_size_request(((WIDTH - 36) as f64 * health_share(snap)).round() as i32, 6);
        while let Some(c) = self.lines.first_child() {
            self.lines.remove(&c);
        }
        for i in &snap.indexers {
            let (state, facts, ok) = indexer_lines(i);
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let name = gtk::Label::new(Some(&i.name));
            name.add_css_class("lb-cw-row");
            name.set_xalign(0.0);
            name.set_hexpand(true);
            name.set_ellipsize(gtk::pango::EllipsizeMode::End);
            let st = gtk::Label::new(Some(&state));
            st.add_css_class(if ok { "lb-cw-num" } else { "lb-cw-line" });
            row.append(&name);
            row.append(&st);
            self.lines.append(&row);
            let f = gtk::Label::new(Some(&facts));
            f.add_css_class("lb-cw-dim");
            f.set_xalign(0.0);
            self.lines.append(&f);
        }
        if snap.indexers.is_empty() {
            let l = gtk::Label::new(Some("None set up yet"));
            l.add_css_class("lb-cw-dim");
            l.set_xalign(0.0);
            self.lines.append(&l);
        }
        self.latest.set_text(snap.last.as_deref().unwrap_or("Nothing yet"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idx(enabled: bool, blocked: bool, queries: u64, failed: u64) -> IndexerInfo {
        IndexerInfo { name: "X".into(), enabled, blocked_until: blocked.then(|| "later".into()), queries, grabs: 1, failed, avg_ms: 230 }
    }

    #[test]
    fn an_indexer_reads_ready_paused_failing_or_off_with_its_figures() {
        assert_eq!(indexer_lines(&idx(true, false, 4, 0)), ("Ready".into(), "4 searches  \u{b7}  1 grab  \u{b7}  230 ms".into(), true));
        assert_eq!(indexer_lines(&idx(true, true, 4, 0)).0, "Paused");
        assert_eq!(indexer_lines(&idx(true, false, 4, 3)).0, "Failing");
        assert_eq!(indexer_lines(&idx(false, false, 0, 0)).0, "Off");
        assert!(indexer_lines(&idx(true, false, 1, 0)).1.starts_with("1 search  "));
    }

    #[test]
    fn the_bar_is_the_share_of_enabled_indexers_that_are_healthy() {
        let s = |v| ProwlarrSnapshot { indexers: v, events: 0, last: None };
        assert_eq!(health_share(&s(vec![])), 0.0);
        assert_eq!(health_share(&s(vec![idx(true, false, 2, 0), idx(true, true, 2, 0)])), 0.5);
        assert_eq!(health_share(&s(vec![idx(true, false, 2, 0), idx(false, false, 0, 0)])), 1.0);
    }
}
