//! GTK rendering of [`crate::keyboard::KeyboardScreen`] (W840): a big cap grid, suggestions on top.

use crate::keyboard::KeyboardScreen;
use crate::screen::Screen;
use gtk4 as gtk;
use gtk::prelude::*;

pub struct KeyboardView {
    root: gtk::Box,
    entry: gtk::Label,
    suggestions: gtk::Box,
    grid: gtk::Grid,
}

impl KeyboardView {
    pub fn new() -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 12);
        root.add_css_class("lb-keyboard");
        let entry = gtk::Label::builder().xalign(0.0).build();
        entry.add_css_class("lb-title");
        let suggestions = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let grid = gtk::Grid::builder().row_spacing(8).column_spacing(8).build();
        root.append(&entry);
        root.append(&suggestions);
        root.append(&grid);
        Self { root, entry, suggestions, grid }
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.root
    }

    /// Redraw from the model. Cheap enough to call after every key.
    pub fn render(&self, k: &KeyboardScreen) {
        self.entry.set_text(&format!("{}▏", k.text()));
        while let Some(c) = self.suggestions.first_child() {
            self.suggestions.remove(&c);
        }
        let focused = k.focused();
        for (i, s) in k.suggestions().iter().enumerate() {
            let b = gtk::Label::new(Some(s));
            b.add_css_class("lb-key-cap");
            b.add_css_class("lb-suggestion");
            if focused == Some(1000 + i as u32) {
                b.add_css_class("lb-focused");
            }
            self.suggestions.append(&b);
        }
        while let Some(c) = self.grid.first_child() {
            self.grid.remove(&c);
        }
        let cols = k.columns();
        for (i, cell) in k.cells().iter().enumerate() {
            let text = if matches!(cell, crate::keyboard::Cell::Submit) { k.submit_label().to_string() } else { cell.label(k.is_shifted()) };
            let cap = gtk::Label::new(Some(&text));
            cap.add_css_class("lb-key-cap");
            if focused == Some(i as u32) {
                cap.add_css_class("lb-focused");
            }
            let (row, col) = (i / cols, i % cols);
            if i >= cols * 4 {
                // The five action keys share the bottom row.
                let (start, span) = super::keyboard::ACTION_SPANS[(i - cols * 4).min(super::keyboard::ACTION_SPANS.len() - 1)];
                self.grid.attach(&cap, start, row as i32, span, 1);
            } else {
                self.grid.attach(&cap, col as i32, row as i32, 1, 1);
            }
        }
    }
}

impl Default for KeyboardView {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::Action;

    #[test]
    fn renders_text_suggestions_and_focus() {
        let _ = crate::view::on_gtk(|| {
            let mut k = KeyboardScreen::new(Box::new(|p: &str| if p == "n" { vec!["news".to_string()] } else { vec![] }));
            let v = KeyboardView::new();
            v.render(&k);
            assert!(v.grid.first_child().is_some());
            for a in [Action::Down, Action::Left, Action::Ok] {
                k.handle(a, 0);
            }
            v.render(&k);
            assert_eq!(k.text(), "n");
            assert!(v.suggestions.first_child().is_some(), "suggestion for n shown");
        });
    }
}
