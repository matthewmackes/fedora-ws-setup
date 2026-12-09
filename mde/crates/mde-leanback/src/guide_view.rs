//! GTK views for the guide models (W850-W856, feature `gtk`). They only draw what the models in
//! [`crate::guide_model`] say: call `update(&model)` after every action or tick. Virtualised: a
//! view owns one widget per *visible* row (a pool sized to the viewport) and one widget per cell
//! inside the visible time window, never one per channel or programme (R9).
//!
//! Not done here: poster/fanart decoding (W848); the panel exposes the URLs via the model and shows
//! a placeholder block where the image goes.

use crate::guide_model::{fmt_hm, FocusPanel, MiniGuide, PanelStatus, ShelfGuide, TimelineGuide, VisibleRow};
use crate::metrics::Metrics;
use gtk::prelude::*;
use gtk4 as gtk;

fn label(text: &str, classes: &[&str]) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.set_xalign(0.0);
    l.set_ellipsize(gtk::pango::EllipsizeMode::End);
    l.set_single_line_mode(true);
    for c in classes {
        l.add_css_class(c);
    }
    l
}

fn clear_fixed(f: &gtk::Fixed) {
    while let Some(c) = f.first_child() {
        f.remove(&c);
    }
}

fn clear_box(b: &gtk::Box) {
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
}

fn set_a11y(w: &impl IsA<gtk::Accessible>, text: &str) {
    w.update_property(&[gtk::accessible::Property::Label(text)]);
}

/// One badge as a widget. "ON SERVER" is the server icon (it says "On your server" when hovered or read out); the rest are words.
fn badge_widget(text: &str, classes: &[&str]) -> gtk::Widget {
    use gtk::prelude::*;
    if text == "ON SERVER" {
        let img = gtk::Image::new();
        if crate::sourceicon::set(&img, "Jellyfin", 22, crate::theme::ACCENT) {
            img.set_tooltip_text(Some("On your server"));
            img.update_property(&[gtk::accessible::Property::Label("On your server")]);
            img.set_valign(gtk::Align::Center);
            return img.upcast();
        }
    }
    label(text, classes).upcast()
}

fn badge_text(b: &crate::guide::Badges) -> Vec<&'static str> {
    let mut v = Vec::new();
    if b.live {
        v.push("LIVE");
    }
    if b.new {
        v.push("NEW");
    }
    if b.hd {
        v.push("HD");
    }
    if b.repeat {
        v.push("R");
    }
    if b.local {
        v.push("ON SERVER");
    }
    v
}

// ---------------------------------------------------------------------------------------------

struct RowWidgets {
    root: gtk::Box,
    /// Channel logo (loaded through the host's image loader) and the url it currently shows.
    logo: gtk::Picture,
    logo_url: std::cell::RefCell<Option<String>>,
    chan: gtk::Label,
    /// Which service the channel is from (Pluto, Samsung, Tubi).
    tag: gtk::Label,
    tag_icon: gtk::Image,
    cells: gtk::Fixed,
    /// Cell widgets are pooled and re-used: creating and styling fresh widgets on every scroll step
    /// cost whole frames on the T480 (W886).
    pool: std::cell::RefCell<Vec<CellWidgets>>,
    nowline: gtk::Box,
}

struct CellWidgets {
    cell: gtk::Box,
    title: gtk::Label,
    badges: gtk::Box,
    badge_key: std::cell::RefCell<Vec<&'static str>>,
    progress: gtk::ProgressBar,
}

const CELL_STATE_CLASSES: [&str; 5] = ["lb-guide-cell-airing", "lb-guide-cell-soon", "lb-guide-cell-reminder", "lb-guide-cell-focused", "lb-focused"];

/// The Timeline grid: chips, time header, a sticky channel column, 30-minute columns and the now line.
/// A cheap fingerprint of what a view would draw. `update()` is called every frame by some hosts;
/// rebuilding GTK widgets each time dropped frames (W886), so unchanged state is skipped.
fn signature(parts: &[&dyn std::fmt::Debug]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for p in parts {
        format!("{p:?}").hash(&mut h);
    }
    h.finish()
}

pub struct TimelineView {
    root: gtk::Box,
    /// Top band: an empty slot for the live preview (the host floats the picture over it) and the focus panel.
    panel: FocusPanelView,
    preview: (i32, i32),
    rows_fit: usize,
    logo_px: i32,
    logo_loader: Option<Box<dyn Fn(&str, &gtk::Picture)>>,
    chips: gtk::Box,
    /// The genre chips scroll sideways inside this, so a long list never widens the whole guide.
    chips_scroll: gtk::ScrolledWindow,
    /// The preview well. The host mounts the live picture here so it stays in the slot.
    slot: gtk::Overlay,
    live_badge: gtk::Label,
    /// "Tuning…" / "Buffering…" over the preview picture.
    preview_status: gtk::Label,
    /// Channel logo in the preview well, until the host's live picture covers it.
    preview_logo: gtk::Picture,
    preview_logo_url: std::cell::RefCell<Option<String>>,
    /// An on-demand guide shows the focused programme's picture in the preview well instead of the channel logo.
    art_override: std::cell::Cell<bool>,
    /// The focused cell whose title is too long: its label, the whole title and how many characters fit (for the marquee).
    marquee: std::cell::RefCell<Option<(gtk::Label, String, usize)>>,
    char_px: f64,
    header: gtk::Fixed,
    body: gtk::Box,
    rows: Vec<RowWidgets>,
    col_px: i32,
    chan_px: i32,
    row_px: i32,
    last_sig: std::cell::Cell<Option<u64>>,
    /// Per-row fingerprints: a cursor move changes two rows, not all of them.
    row_sigs: std::cell::RefCell<Vec<Option<u64>>>,
}

/// How much larger the Live TV guide is drawn than the rest of the UI.
pub const GUIDE_SCALE: f64 = 1.15;

impl TimelineView {
    pub fn new(m: &Metrics) -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, (m.gap / 3).max(2));
        root.set_hexpand(true);
        root.set_vexpand(true);
        // The navigation icons and the Back pill sit in a strip along the bottom edge; keep the grid's last row clear of it (W1487).
        let bottom_strip = (76.0 * m.scale).round() as i32;
        root.set_margin_bottom(bottom_strip);
        root.add_css_class("lb-root");
        let chips = gtk::Box::new(gtk::Orientation::Horizontal, m.gap / 2);
        let chips_scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::External)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_width(false)
            .propagate_natural_height(true)
            .child(&chips)
            .build();
        let header = gtk::Fixed::new();
        header.add_css_class("lb-guide-header");
        let body = gtk::Box::new(gtk::Orientation::Vertical, (m.gap / 4).max(2));
        // Screen size from the safe margins (5 % of each side).
        let (sw, sh) = (m.margin_x * 20, m.margin_y * 20);
        let (inner_w, inner_h) = (sw - 2 * m.margin_x, sh - 2 * m.margin_y);
        // Top band: a 16:9 preview slot on the left (about a third of the width), the focus panel beside it.
        let pw = inner_w * 3 / 10;
        let preview = (pw, pw * 9 / 16);
        let band = gtk::Box::new(gtk::Orientation::Horizontal, m.gap);
        let slot = gtk::Overlay::new();
        slot.set_size_request(preview.0, preview.1);
        slot.set_hexpand(false);
        slot.set_overflow(gtk::Overflow::Hidden);
        slot.add_css_class("lb-guide-cell");
        let preview_logo = gtk::Picture::new();
        preview_logo.set_content_fit(gtk::ContentFit::Contain);
        preview_logo.set_can_shrink(true);
        preview_logo.set_hexpand(true);
        preview_logo.set_vexpand(true);
        slot.set_child(Some(&preview_logo));
        let live = label("LIVE", &["lb-badge", "lb-badge-live"]);
        live.set_halign(gtk::Align::Start);
        live.set_valign(gtk::Align::End);
        live.set_margin_start(8);
        live.set_margin_bottom(8);
        slot.add_overlay(&live);
        let preview_status = label("", &["lb-preview-status"]);
        preview_status.set_halign(gtk::Align::Center);
        preview_status.set_valign(gtk::Align::Center);
        preview_status.set_visible(false);
        slot.add_overlay(&preview_status);
        let panel = FocusPanelView::new(m);
        panel.widget().set_hexpand(true);
        panel.widget().set_valign(gtk::Align::Fill);
        band.append(&slot);
        band.append(panel.widget());
        root.append(&band);
        root.append(&chips_scroll);
        root.append(&header);
        root.append(&body);
        // Grid: 6 half-hour columns (3 h) share the width left of the channel column; rows fill what the band leaves.
        // The guide is drawn 15 % larger than the rest of the UI (text, rows, logos and the channel column).
        let row_h = (m.row_h as f64 * GUIDE_SCALE).round() as i32;
        let logo_px = row_h * 5 / 4;
        // The channel column also holds the source tag (PLUTO / SAMSUNG / TUBI), so it is wider by about a third of a menu.
        let chan_px = ((m.menu_w * 7 / 10 + m.gap * 2) as f64 * GUIDE_SCALE).round() as i32 + logo_px + m.menu_w * 35 / 100;
        let col_px = ((inner_w - chan_px) / 6).max(40);
        let gap = (m.gap / 4).max(2);
        let used = preview.1 + row_h + row_h + 3 * (m.gap / 3).max(2);
        let rows_fit = (((inner_h - bottom_strip - used) / (row_h + gap)).max(3)) as usize;
        Self {
            root,
            panel,
            preview,
            rows_fit,
            logo_px,
            logo_loader: None,
            chips,
            chips_scroll,
            slot,
            live_badge: live,
            preview_status,
            preview_logo,
            preview_logo_url: Default::default(),
            art_override: Default::default(),
            marquee: Default::default(),
            char_px: (m.font_px as f64 * 0.5).max(8.0),
            header,
            body,
            rows: Vec::new(),
            col_px,
            chan_px,
            row_px: row_h,
            last_sig: Default::default(),
            row_sigs: Default::default(),
        }
    }

    /// Advance the marquee on the focused title (called a few times a second); nothing happens when the title fits.
    pub fn tick_marquee(&self, step: usize) {
        if let Some((label, full, chars)) = self.marquee.borrow().as_ref() {
            label.set_text(&crate::marquee::window(full, *chars, step));
        }
    }

    /// Show this picture in the preview well (the focused programme's thumbnail), or fall back to the channel logo with `None`.
    pub fn set_preview_art(&self, url: Option<&str>) {
        self.art_override.set(url.is_some());
        // An on-demand guide has no live overview well: the focus panel takes the whole band.
        self.slot.set_visible(url.is_none());
        self.panel.on_demand.set(url.is_some());
        let Some(url) = url else { return };
        if self.preview_logo_url.borrow().as_deref() == Some(url) {
            return;
        }
        *self.preview_logo_url.borrow_mut() = Some(url.to_string());
        self.preview_logo.set_content_fit(gtk::ContentFit::Cover);
        self.preview_logo.set_paintable(None::<&gtk::gdk::Paintable>);
        if let Some(load) = &self.logo_loader {
            load(url, &self.preview_logo);
        }
    }

    /// Show "Buffering…" (or similar) over the preview, or nothing.
    pub fn set_preview_status(&self, text: Option<&str>) {
        self.preview_status.set_visible(text.is_some());
        if let Some(t) = text {
            self.preview_status.set_text(t);
        }
    }

    /// How channel logos get loaded and shown (the host decodes and caches images).
    pub fn set_logo_loader(&mut self, f: impl Fn(&str, &gtk::Picture) + 'static) {
        let f = std::rc::Rc::new(f);
        self.panel.set_art_loader(f.clone());
        self.logo_loader = Some(Box::new(move |url, pic| f(url, pic)));
    }

    /// Size of the preview slot (px).
    pub fn preview_size(&self) -> (i32, i32) {
        self.preview
    }

    /// Put the live picture in the preview well, under the LIVE badge. Call `unparent` on it before dropping this view.
    pub fn mount_preview(&self, picture: &impl IsA<gtk::Widget>) {
        let w = picture.upcast_ref::<gtk::Widget>();
        w.unparent();
        w.set_halign(gtk::Align::Fill);
        w.set_valign(gtk::Align::Fill);
        w.set_hexpand(true);
        w.set_vexpand(true);
        w.set_margin_start(0);
        w.set_margin_top(0);
        w.set_margin_end(0);
        w.set_margin_bottom(0);
        w.set_size_request(self.preview.0, self.preview.1);
        self.slot.add_overlay(w);
        w.insert_before(&self.live_badge, Some(&self.slot));
        // The status message goes on top of the picture, never under it.
        self.slot.remove_overlay(&self.preview_status);
        self.slot.add_overlay(&self.preview_status);
    }

    /// How many channel rows fit under the top band.
    pub fn rows_fit(&self) -> usize {
        self.rows_fit
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.root
    }

    /// Number of row widgets alive (equals the viewport, not the channel count).
    pub fn row_widgets(&self) -> usize {
        self.rows.len()
    }

    /// Cell widgets currently in use (visible) across all rows.
    pub fn cell_widgets(&self) -> usize {
        self.rows.iter().map(|r| r.pool.borrow().iter().filter(|c| c.cell.is_visible()).count()).sum()
    }

    fn ensure_rows(&mut self, n: usize, cols: usize) {
        while self.rows.len() < n {
            let root = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            let chan = label("", &[]);
            // Must not hexpand: in a wide host panel the channel column stole the free space and
            // shoved the timeline Fixed to the far right (empty middle, cells stacked on the edge).
            chan.set_hexpand(false);
            let logo = gtk::Picture::new();
            logo.set_can_shrink(true);
            logo.set_content_fit(gtk::ContentFit::Contain);
            logo.set_size_request(self.logo_px, self.row_px - 26);
            let chan_box = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            chan_box.add_css_class("lb-guide-chan");
            chan_box.set_size_request(self.chan_px, self.row_px);
            chan_box.set_hexpand(false);
            let tag = gtk::Label::new(None);
            tag.add_css_class("lb-guide-tag");
            tag.set_valign(gtk::Align::Center);
            chan_box.append(&logo);
            chan_box.append(&chan);
            chan_box.append(&tag);
            let tag_icon = gtk::Image::new();
            tag_icon.set_valign(gtk::Align::Center);
            tag_icon.set_visible(false);
            chan_box.append(&tag_icon);
            let cells = gtk::Fixed::new();
            cells.set_size_request(self.col_px * cols as i32, self.row_px);
            cells.set_hexpand(true);
            root.append(&chan_box);
            root.append(&cells);
            self.body.append(&root);
            let nowline = gtk::Box::new(gtk::Orientation::Vertical, 0);
            nowline.add_css_class("lb-guide-nowline");
            nowline.set_size_request(3, self.row_px);
            cells.put(&nowline, 0.0, 0.0);
            nowline.set_visible(false);
            self.rows.push(RowWidgets { root, logo, logo_url: Default::default(), chan, tag, tag_icon, cells, pool: Default::default(), nowline });
        }
        for r in &self.rows {
            r.cells.set_size_request(self.col_px * cols as i32, self.row_px);
        }
    }

    pub fn update(&mut self, g: &TimelineGuide) {
        let (vis, chips, header, cols) = (g.visible_rows(), g.chips(), g.header(), g.cols());
        let panel = g.panel(u64::MAX);
        let sig = signature(&[&vis, &chips, &header, &cols, &panel]);
        if self.last_sig.get() == Some(sig) {
            return;
        }
        self.last_sig.set(Some(sig));
        if let Some(ch) = g.focused_channel() {
            if !self.art_override.get() && *self.preview_logo_url.borrow() != ch.logo_url {
                *self.preview_logo_url.borrow_mut() = ch.logo_url.clone();
                self.preview_logo.set_paintable(None::<&gtk::gdk::Paintable>);
                if let (Some(url), Some(load)) = (&ch.logo_url, &self.logo_loader) {
                    load(url, &self.preview_logo);
                }
            }
        }
        if let Some(p) = &panel {
            self.panel.update(p);
        }
        let cols = g.cols();
        self.ensure_rows(g.viewport_rows(), cols);

        clear_box(&self.chips);
        for c in g.chips() {
            // Chips keep their natural width (no ellipsis): a long genre list scrolls rather than
            // collapsing every label to "…".
            let l = gtk::Label::new(Some(&c.label));
            l.set_xalign(0.0);
            l.set_single_line_mode(true);
            for cls in if c.active { ["lb-guide-chip", "lb-guide-chip-active"] } else { ["lb-guide-chip", ""] } {
                if !cls.is_empty() {
                    l.add_css_class(cls);
                }
            }
            self.chips.append(&l);
        }
        // Keep the active chip in view.
        {
            let (mut x, mut active_x, mut seen) = (0, 0, false);
            let mut child = self.chips.first_child();
            while let Some(w) = child {
                if w.has_css_class("lb-guide-chip-active") {
                    active_x = x;
                    seen = true;
                }
                x += w.measure(gtk::Orientation::Horizontal, -1).1 + self.chips.spacing();
                child = w.next_sibling();
            }
            self.chips_scroll.hadjustment().set_value(if seen { (active_x - 120).max(0) as f64 } else { 0.0 });
        }

        // An on-demand guide (YouTube) has no schedule: no time ruler.
        self.header.set_visible(!self.art_override.get());
        clear_fixed(&self.header);
        self.header.set_size_request(self.chan_px + self.col_px * cols as i32, self.row_px);
        for (i, t) in g.header().iter().enumerate() {
            // A label placed in a Fixed gets no width of its own and would show only "…": give it a column.
            let l = label(&fmt_hm(*t, g.timezone()), &["lb-guide-header"]);
            l.set_size_request(self.col_px, -1);
            l.set_xalign(0.0);
            self.header.put(&l, (self.chan_px + i as i32 * self.col_px) as f64, 0.0);
        }

        let mut sigs = self.row_sigs.borrow_mut();
        sigs.resize(self.rows.len(), None);
        for (i, rw) in self.rows.iter().enumerate() {
            match vis.get(i) {
                Some(v) => {
                    rw.root.set_visible(true);
                    let sig = signature(&[v, &self.col_px]);
                    if sigs[i] != Some(sig) {
                        sigs[i] = Some(sig);
                        self.fill_row(rw, v, g);
                    }
                }
                None => {
                    rw.root.set_visible(false);
                    sigs[i] = None;
                }
            }
        }
    }

    fn fill_row(&self, rw: &RowWidgets, v: &VisibleRow, g: &TimelineGuide) {
        let num = v.channel.number.map(|n| format!("{n}  ")).unwrap_or_default();
        let star = if v.favourite { "\u{2605} " } else { "" };
        rw.chan.set_text(&format!("{num}{star}{}", v.channel.name));
        rw.tag.set_text(&v.channel.source.to_uppercase());
        for k in ["lb-tag-pluto", "lb-tag-samsung", "lb-tag-tubi"] {
            rw.tag.remove_css_class(k);
        }
        rw.tag.add_css_class(&format!("lb-tag-{}", v.channel.source.to_lowercase()));
        // An icon stands in for the word when the source has one.
        let icon = crate::sourceicon::set(&rw.tag_icon, &v.channel.source, 26, crate::theme::ACCENT);
        rw.tag.set_visible(!v.channel.source.is_empty() && !icon);
        if *rw.logo_url.borrow() != v.channel.logo_url {
            *rw.logo_url.borrow_mut() = v.channel.logo_url.clone();
            rw.logo.set_paintable(None::<&gtk::gdk::Paintable>);
            if let (Some(url), Some(load)) = (&v.channel.logo_url, &self.logo_loader) {
                load(url, &rw.logo);
            }
        }
        if v.favourite {
            rw.chan.add_css_class("lb-guide-chan-fav");
        } else {
            rw.chan.remove_css_class("lb-guide-chan-fav");
        }
        let mut pool = rw.pool.borrow_mut();
        let placeholders = if v.cells.is_empty() { vec![crate::guide_model::Cell {
            programme_id: String::new(),
            title: "Updating the guide\u{2026}".into(),
            col_start: 0.0,
            col_span: 2.0,
            clipped_left: false,
            clipped_right: false,
            progress: 0.0,
            airing: false,
            soon: false,
            badges: Default::default(),
            reminder: false,
            focused: false,
        }] } else { Vec::new() };
        let cells: Vec<&crate::guide_model::Cell> = if v.cells.is_empty() { placeholders.iter().collect() } else { v.cells.iter().collect() };
        while pool.len() < cells.len() {
            let cell = gtk::Box::new(gtk::Orientation::Vertical, 0);
            cell.add_css_class("lb-guide-cell");
            cell.add_css_class("lb-focusable");
            let top = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            let title = label("", &[]);
            title.set_hexpand(true);
            let badges = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            top.append(&title);
            top.append(&badges);
            cell.append(&top);
            let progress = gtk::ProgressBar::new();
            progress.add_css_class("lb-progress");
            cell.append(&progress);
            rw.cells.put(&cell, 0.0, 0.0);
            pool.push(CellWidgets { cell, title, badges, badge_key: Default::default(), progress });
        }
        for (i, cw) in pool.iter().enumerate() {
            let Some(c) = cells.get(i) else {
                cw.cell.set_visible(false);
                continue;
            };
            cw.cell.set_visible(true);
            let w = ((c.col_span * self.col_px as f32) as i32 - 4).max(8);
            cw.cell.set_size_request(w, self.row_px);
            // A short programme cannot fit its badges: drop them and clip, so the cell never outgrows its time slot.
            cw.cell.set_overflow(gtk::Overflow::Hidden);
            cw.badges.set_visible(w >= 170);
            for k in CELL_STATE_CLASSES {
                cw.cell.remove_css_class(k);
            }
            if c.airing {
                cw.cell.add_css_class("lb-guide-cell-airing");
            }
            if c.soon {
                cw.cell.add_css_class("lb-guide-cell-soon");
            }
            if c.reminder {
                cw.cell.add_css_class("lb-guide-cell-reminder");
            }
            if c.focused {
                cw.cell.add_css_class("lb-guide-cell-focused");
                cw.cell.add_css_class("lb-focused");
            }
            let prefix = if c.clipped_left { "\u{25C2} " } else { "" };
            let full = format!("{prefix}{}", c.title);
            cw.title.set_text(&full);
            // A focused title that does not fit slides (the marquee); any other cell that was sliding goes back to its start.
            let chars = (((w - if w >= 170 { 150 } else { 20 }).max(60)) as f64 / self.char_px) as usize;
            let slides = c.focused && crate::marquee::needs_scroll(&full, chars);
            let mut mq = self.marquee.borrow_mut();
            if slides {
                *mq = Some((cw.title.clone(), full, chars));
            } else if mq.as_ref().is_some_and(|(l, _, _)| *l == cw.title) {
                *mq = None;
            }
            drop(mq);
            let badges = badge_text(&c.badges);
            if *cw.badge_key.borrow() != badges {
                clear_box(&cw.badges);
                for b in &badges {
                    cw.badges.append(&badge_widget(b, &if *b == "LIVE" { vec!["lb-badge", "lb-badge-live"] } else { vec!["lb-badge"] }));
                }
                *cw.badge_key.borrow_mut() = badges;
            }
            cw.progress.set_visible(c.airing && w >= 170 && !self.art_override.get());
            if c.airing {
                cw.progress.set_fraction(c.progress as f64);
            }
            set_a11y(&cw.cell, &format!("{}, {} {}", c.title, v.channel.name, if c.airing { "on now" } else { "" }));
            rw.cells.move_(&cw.cell, (c.col_start * self.col_px as f32) as f64 + 2.0, 0.0);
        }
        match g.now_line().filter(|_| !self.art_override.get()) {
            Some(x) => {
                rw.nowline.set_size_request(3, self.row_px);
                rw.cells.move_(&rw.nowline, (x * self.col_px as f32) as f64, 0.0);
                rw.nowline.set_visible(true);
            }
            None => rw.nowline.set_visible(false),
        }
    }
}

// ---------------------------------------------------------------------------------------------

/// The YouTube Shelf: channel label on the left, newest videos to the right.
pub struct ShelfView {
    root: gtk::Box,
    rows: Vec<(gtk::Box, gtk::Label, gtk::Box)>,
    m: Metrics,
    last_sig: std::cell::Cell<Option<u64>>,
}

impl ShelfView {
    pub fn new(m: &Metrics) -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, m.gap / 3);
        root.add_css_class("lb-root");
        Self { root, rows: Vec::new(), m: *m, last_sig: Default::default() }
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.root
    }

    pub fn row_widgets(&self) -> usize {
        self.rows.len()
    }

    pub fn card_widgets(&self) -> usize {
        self.rows
            .iter()
            .map(|(_, _, cards)| {
                let mut n = 0;
                let mut c = cards.first_child();
                while let Some(w) = c {
                    n += 1;
                    c = w.next_sibling();
                }
                n
            })
            .sum()
    }

    pub fn update(&mut self, g: &ShelfGuide, viewport_rows: usize) {
        let vis = g.visible_rows();
        let sig = signature(&[&vis, &viewport_rows]);
        if self.last_sig.get() == Some(sig) {
            return;
        }
        self.last_sig.set(Some(sig));
        while self.rows.len() < viewport_rows {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, self.m.gap / 2);
            let chan = label("", &["lb-guide-chan"]);
            chan.set_size_request(self.m.menu_w * 7 / 10, self.m.row_h * 2);
            let cards = gtk::Box::new(gtk::Orientation::Horizontal, self.m.gap / 2);
            row.append(&chan);
            row.append(&cards);
            self.root.append(&row);
            self.rows.push((row, chan, cards));
        }
        for (i, (row, chan, cards)) in self.rows.iter().enumerate() {
            let Some(v) = vis.get(i) else {
                row.set_visible(false);
                continue;
            };
            row.set_visible(true);
            chan.set_text(&format!("{}{}{}", if v.favourite { "\u{2605} " } else { "" }, v.channel.name, if v.unwatched > 0 { format!("  ({})", v.unwatched) } else { String::new() }));
            if v.header_focused {
                chan.add_css_class("lb-guide-cell-focused");
            } else {
                chan.remove_css_class("lb-guide-cell-focused");
            }
            clear_box(cards);
            for c in &v.items {
                let card = gtk::Box::new(gtk::Orientation::Vertical, 2);
                card.add_css_class("lb-guide-card");
                card.add_css_class("lb-focusable");
                if c.watched {
                    card.add_css_class("lb-guide-card-watched");
                }
                if c.focused {
                    card.add_css_class("lb-guide-card-focused");
                    card.add_css_class("lb-focused");
                }
                let t = label(&format!("{}{}", if c.watched { "\u{2713} " } else { "" }, c.title), &[]);
                t.set_max_width_chars(14);
                card.append(&t);
                card.append(&label(&crate::guide_model::fmt_date(c.published, 0), &["lb-small", "lb-dim"]));
                set_a11y(&card, &format!("{}{}", c.title, if c.watched { ", watched" } else { "" }));
                cards.append(&card);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------

/// The rich focus panel (W852): title, time, status, description, badges, skeleton while loading.
pub struct FocusPanelView {
    root: gtk::Box,
    title: gtk::Label,
    line: gtk::Label,
    desc: gtk::Label,
    web: gtk::Label,
    extra: gtk::Label,
    badges: gtk::Box,
    progress: gtk::ProgressBar,
    poster: gtk::Picture,
    poster_url: std::cell::RefCell<Option<String>>,
    /// On-demand guide: no schedule text or progress.
    on_demand: std::cell::Cell<bool>,
    art_loader: std::cell::RefCell<Option<std::rc::Rc<dyn Fn(&str, &gtk::Picture)>>>,
    skeleton: gtk::Box,
}

impl FocusPanelView {
    pub fn new(m: &Metrics) -> Self {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, m.gap);
        root.add_css_class("lb-guide-panel");
        let poster = gtk::Picture::new();
        poster.add_css_class("lb-tile");
        poster.set_size_request(m.tile_w * 2 / 3, m.tile_h * 2 / 3);
        poster.set_content_fit(gtk::ContentFit::Cover);
        poster.set_can_shrink(true);
        let col = gtk::Box::new(gtk::Orientation::Vertical, m.gap / 3);
        col.set_hexpand(true);
        let title = label("", &["lb-heading"]);
        let line = label("", &["lb-small", "lb-dim"]);
        let badges = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let progress = gtk::ProgressBar::new();
        progress.add_css_class("lb-progress");
        let desc = gtk::Label::new(None);
        desc.set_wrap(true);
        desc.set_xalign(0.0);
        desc.set_lines(4);
        desc.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let extra = label("", &["lb-small", "lb-dim"]);
        let web = label("From the web", &["lb-guide-web"]);
        let skeleton = gtk::Box::new(gtk::Orientation::Vertical, m.gap / 3);
        for _ in 0..3 {
            let b = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            b.add_css_class("lb-guide-skeleton");
            skeleton.append(&b);
        }
        for w in [title.upcast_ref::<gtk::Widget>(), line.upcast_ref(), badges.upcast_ref(), progress.upcast_ref(), desc.upcast_ref(), extra.upcast_ref(), web.upcast_ref(), skeleton.upcast_ref()] {
            col.append(w);
        }
        root.append(&poster);
        root.append(&col);
        Self { root, title, line, desc, web, extra, badges, progress, poster, poster_url: Default::default(), on_demand: Default::default(), art_loader: Default::default(), skeleton }
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.root
    }

    pub fn is_skeleton_visible(&self) -> bool {
        self.skeleton.is_visible()
    }

    pub fn set_art_loader(&self, f: std::rc::Rc<dyn Fn(&str, &gtk::Picture)>) {
        *self.art_loader.borrow_mut() = Some(f);
    }

    pub fn update(&self, p: &FocusPanel) {
        self.skeleton.set_visible(p.loading);
        let show_art = p.poster_url.is_some() && !p.loading;
        self.poster.set_visible(show_art);
        if self.poster_url.borrow().as_ref() != p.poster_url.as_ref() {
            *self.poster_url.borrow_mut() = p.poster_url.clone();
            self.poster.set_paintable(None::<&gtk::gdk::Paintable>);
            if let (Some(url), Some(load)) = (p.poster_url.as_deref(), self.art_loader.borrow().clone()) {
                load(url, &self.poster);
            }
        }
        for w in [self.title.upcast_ref::<gtk::Widget>(), self.line.upcast_ref(), self.desc.upcast_ref(), self.extra.upcast_ref(), self.badges.upcast_ref()] {
            w.set_visible(!p.loading);
        }
        if p.loading {
            self.progress.set_visible(false);
            self.web.set_visible(false);
            self.title.set_text(&p.channel_name);
            self.title.set_visible(true);
            return;
        }
        self.title.set_text(&p.title);
        let status = match p.status {
            PanelStatus::Live => "On now".to_string(),
            PanelStatus::Upcoming(m) => format!("In {m} min"),
            PanelStatus::Aired => "Aired".to_string(),
            PanelStatus::Unscheduled => String::new(),
        };
        // An on-demand guide has no schedule: no clock times, no made-up length, no "on now".
        let od = self.on_demand.get();
        let (time_text, runtime, status) = if od { (String::new(), String::new(), String::new()) } else { (p.time_text.clone(), p.runtime_min.map(|r| format!("{r} min")).unwrap_or_default(), status) };
        let line: Vec<String> = [p.channel_name.clone(), time_text, runtime, status].into_iter().filter(|s| !s.is_empty()).collect();
        self.line.set_text(&line.join("  \u{00B7}  "));
        self.desc.set_text(p.description.as_deref().unwrap_or("No description available."));
        let mut extra = Vec::new();
        if let Some(r) = &p.meta.rating {
            extra.push(r.clone());
        }
        if let Some(g) = &p.meta.genre {
            extra.push(g.clone());
        }
        if !p.meta.cast.is_empty() {
            extra.push(p.meta.cast.iter().take(4).cloned().collect::<Vec<_>>().join(", "));
        }
        self.extra.set_text(&extra.join("  \u{00B7}  "));
        self.extra.set_visible(!extra.is_empty());
        clear_box(&self.badges);
        for b in badge_text(&p.badges) {
            self.badges.append(&badge_widget(b, &["lb-badge"]));
        }
        match p.progress {
            Some(f) if !od => {
                self.progress.set_fraction(f as f64);
                self.progress.set_visible(true);
            }
            _ => self.progress.set_visible(false),
        }
        self.web.set_visible(p.description_enriched || p.poster_enriched);
    }
}

// ---------------------------------------------------------------------------------------------

/// The mini guide strip over playback.
pub struct MiniGuideView {
    root: gtk::Box,
    rows: Vec<(gtk::Box, gtk::Label, gtk::Label, gtk::ProgressBar)>,
}

impl MiniGuideView {
    pub fn new(m: &Metrics) -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, m.gap / 4);
        root.add_css_class("lb-guide-mini");
        Self { root, rows: Vec::new() }
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.root
    }

    pub fn update(&mut self, g: &MiniGuide) {
        let data = g.rows();
        while self.rows.len() < data.len() {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            let chan = label("", &["lb-guide-chan"]);
            chan.set_width_chars(16);
            let what = label("", &[]);
            what.set_hexpand(true);
            let pb = gtk::ProgressBar::new();
            pb.add_css_class("lb-progress");
            pb.set_valign(gtk::Align::Center);
            pb.set_size_request(120, -1);
            row.append(&chan);
            row.append(&what);
            row.append(&pb);
            self.root.append(&row);
            self.rows.push((row, chan, what, pb));
        }
        for (i, (row, chan, what, pb)) in self.rows.iter().enumerate() {
            let Some(d) = data.get(i) else {
                row.set_visible(false);
                continue;
            };
            row.set_visible(true);
            chan.set_text(&format!("{}{}", d.channel.number.map(|n| format!("{n}  ")).unwrap_or_default(), d.channel.name));
            what.set_text(&match (&d.now_title, &d.next_title) {
                (Some(n), Some(x)) => format!("{n}   \u{25B8} {x}"),
                (Some(n), None) => n.clone(),
                (None, Some(x)) => format!("Next: {x}"),
                _ => "No guide data".to_string(),
            });
            pb.set_fraction(d.now_progress as f64);
            if d.selected {
                row.add_css_class("lb-guide-cell-focused");
                row.add_css_class("lb-focused");
            } else {
                row.remove_css_class("lb-guide-cell-focused");
                row.remove_css_class("lb-focused");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guide::Badges;
    use crate::guide_model::fake::FakeSource;
    use crate::guide_model::{floor_col, PanelMeta, DAY_SECS};
    use crate::view::on_gtk;
    use crate::{Action, Screen};
    use std::cell::RefCell;
    use std::rc::Rc;

    const T0: i64 = 1_700_000_000;

    #[test]
    fn the_theme_css_including_the_guide_block_parses_and_and_the_timeline_view_hides_unused_rows_when_filtered_() {
        // Merged from `the_theme_css_including_the_guide_block_parses_and_the_timeline_view_is_virtualised_and_follows_the_model` and `the_timeline_view_hides_unused_rows_when_filtered_and_the_shelf_view_builds_only_visible_cards`; each runs in its own closure.
        (|| {
        // Merged from `the_theme_css_including_the_guide_block_parses` and `the_timeline_view_is_virtualised_and_follows_the_model`; each runs in its own closure.
        (|| {
        let _ = on_gtk(|| {
            for (w, h) in [(1920, 1080), (3840, 2160), (1366, 768)] {
                let errors: Rc<RefCell<Vec<String>>> = Rc::default();
                let provider = gtk::CssProvider::new();
                let e = errors.clone();
                provider.connect_parsing_error(move |_, s, err| e.borrow_mut().push(format!("{s}: {err}")));
                let css = crate::theme::css(&Metrics::for_output(w, h));
                assert!(css.contains("lb-guide-cell-soon"));
                provider.load_from_string(&css);
                assert!(errors.borrow().is_empty(), "{w}x{h}: {:?}", errors.borrow());
            }
        });
    })();
        (|| {
        let _ = on_gtk(|| {
            let (src, _) = FakeSource::timeline(400, 1800, floor_col(T0) - 3 * DAY_SECS);
            let mut g = TimelineGuide::new(Box::new(src), T0);
            g.set_viewport(8, 6);
            let mut v = TimelineView::new(&Metrics::default());
            v.update(&g);
            assert_eq!(v.row_widgets(), 8, "one widget row per viewport row, not per channel");
            assert!(v.cell_widgets() <= 8 * 9, "cells exist only inside the window: {}", v.cell_widgets());
            let n = v.cell_widgets();
            g.handle(Action::PageDown, 100);
            for _ in 0..30 {
                g.handle(Action::Down, 200);
            }
            v.update(&g);
            assert_eq!(v.row_widgets(), 8, "scrolling reuses the pool");
            assert!(v.cell_widgets() <= 8 * 9 && n > 0);
        });
    })();
    })();
        (|| {
        // Merged from `the_timeline_view_hides_unused_rows_when_filtered` and `the_shelf_view_builds_only_visible_cards`; each runs in its own closure.
        (|| {
        let _ = on_gtk(|| {
            let (src, _) = FakeSource::timeline(5, 1800, floor_col(T0) - DAY_SECS);
            let mut g = TimelineGuide::new(Box::new(src), T0);
            let mut v = TimelineView::new(&Metrics::default());
            v.update(&g);
            g.set_search("channel 2");
            v.update(&g);
            assert_eq!(v.rows.iter().filter(|r| r.root.is_visible()).count(), 1);
        });
    })();
        (|| {
        let _ = on_gtk(|| {
            let (src, _) = FakeSource::shelf(100, 40);
            let mut g = ShelfGuide::new(Box::new(src));
            g.set_viewport(4, 5);
            let mut v = ShelfView::new(&Metrics::default());
            v.update(&g, 4);
            assert_eq!(v.row_widgets(), 4);
            assert_eq!(v.card_widgets(), 4 * 5);
        });
    })();
    })();
    }

    #[test]
    fn the_panel_shows_a_skeleton_then_content_with_the_web_label_and_the_mini_guide_view_builds() {
        // Merged from `the_panel_shows_a_skeleton_then_content_with_the_web_label` and `the_mini_guide_view_builds`; each runs in its own closure.
        (|| {
        let _ = on_gtk(|| {
            let (src, _) = FakeSource::timeline(1, 1800, floor_col(T0) - DAY_SECS);
            let g = TimelineGuide::new(Box::new(src), T0);
            let ch = g.focused_channel().unwrap().clone();
            let v = FocusPanelView::new(&Metrics::default());
            v.update(&FocusPanel::skeleton(&ch));
            assert!(v.is_skeleton_visible() && !v.desc.is_visible());
            let mut p = FocusPanel::from_programme(&ch, g.focused_programme().unwrap(), T0, 0).with_meta(PanelMeta { rating: Some("PG".into()), ..Default::default() });
            p.description = Some("A plot".into());
            p.description_enriched = true;
            p.badges = Badges { new: true, ..Default::default() };
            v.update(&p);
            assert!(!v.is_skeleton_visible() && v.desc.is_visible() && v.web.is_visible());
            assert_eq!(v.desc.text(), "A plot");
            assert!(v.extra.text().contains("PG"));
        });
    })();
        (|| {
        let _ = on_gtk(|| {
            let (src, _) = FakeSource::timeline(10, 1800, floor_col(T0) - DAY_SECS);
            let g = crate::guide_model::MiniGuide::new(Box::new(src), "c3", T0);
            let mut v = MiniGuideView::new(&Metrics::default());
            v.update(&g);
            assert_eq!(v.rows.len(), 5);
        });
    })();
    }
}
