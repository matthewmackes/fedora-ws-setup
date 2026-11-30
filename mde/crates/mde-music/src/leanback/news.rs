//! Happening Now (W1060-W1062): headlines and alerts from the shared pipeline in `mde-video` (the same feeds, back-off and
//! ordering Video and WNY Now use), as tiles on Music Home and as reading cards.

use super::text_panel::TextPanel;
use super::Tile;
use nv::cameras::chyron::{note_for, Item, Kind};

/// A tile for item `index` (its id is `news:<index>`, resolved against the current list when opened).
pub fn tile(index: usize, it: &Item) -> Tile {
    let alert = matches!(it.kind, Kind::Alert(_));
    Tile {
        id: format!("news:{index}"),
        title: it.text.clone(),
        subtitle: it.source.clone(),
        art_url: None,
        badge: Some(if alert { "ALERT" } else { "NEWS" }.into()),
    }
}

/// The reading card: the headline, where it is from and how old it is, then the summary (or an honest note when the feed gave none).
pub fn card(it: &Item, now: i64) -> TextPanel {
    let mut by = it.source.clone();
    if let Some(n) = note_for(it, now) {
        by.push_str(" \u{b7} ");
        by.push_str(&n);
    }
    let body = it.summary.clone().unwrap_or_default();
    TextPanel::new(&it.text, &by, &body)
}

/// The one line the ticker scrolls: each headline with its source, alerts first (the shared ordering already puts them first),
/// separated by a bullet. Empty when there is nothing to show.
pub fn ticker_text(items: &[Item]) -> String {
    items.iter().take(12).map(|i| format!("{}: {}", i.source, i.text)).collect::<Vec<_>>().join("   \u{2022}   ")
}

/// Where the left edge of the text is at time `t` seconds: it enters from the right edge, crosses at `speed` pixels a second, and
/// starts again once it has fully left, so there is always one clean pass. Never reads past the text.
pub fn ticker_x(width: f64, text_w: f64, t: f64, speed: f64) -> f64 {
    let cycle = (width + text_w).max(1.0);
    width - (t * speed).rem_euclid(cycle)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(kind: Kind, summary: Option<&str>) -> Item {
        Item { kind, source: "WIVB".into(), text: "Lake effect snow warning".into(), published: Some(1000), expires: None, url: None, note: None, summary: summary.map(String::from) }
    }

    #[test]
    fn a_tile_names_the_headline_its_source_and_whether_it_is_an_alert() {
        let t = tile(3, &item(Kind::News, None));
        assert_eq!((t.id.as_str(), t.title.as_str(), t.subtitle.as_str(), t.badge.as_deref()), ("news:3", "Lake effect snow warning", "WIVB", Some("NEWS")));
        assert_eq!(tile(0, &item(Kind::Alert(nv::cameras::weather::Severity::Extreme), None)).badge.as_deref(), Some("ALERT"));
    }

    #[test]
    fn the_card_shows_the_summary_when_there_is_one_and_stays_empty_when_there_is_not() {
        let c = card(&item(Kind::News, Some("Snow is coming.")), 1600);
        assert_eq!(c.title(), "Lake effect snow warning");
        assert!(c.byline().starts_with("WIVB"), "{}", c.byline());
        assert_eq!(c.visible(), ["Snow is coming."]);
        assert!(card(&item(Kind::News, None), 1600).is_empty());
    }

    #[test]
    fn the_ticker_joins_the_headlines_with_their_sources_and_scrolls_right_to_left_in_one_clean_pass() {
        let a = Item { kind: Kind::News, source: "NPR".into(), text: "One".into(), published: None, expires: None, url: None, note: None, summary: None };
        let b = Item { source: "WIVB".into(), text: "Two".into(), ..a.clone() };
        assert_eq!(ticker_text(&[a.clone(), b]), "NPR: One   \u{2022}   WIVB: Two");
        assert_eq!(ticker_text(&[]), "");
        assert_eq!(ticker_text(&vec![a; 40]).matches("NPR").count(), 12, "at most 12 items");
        // Starts at the right edge, moves left, and the whole text has left when the pass ends.
        assert_eq!(ticker_x(1000.0, 600.0, 0.0, 100.0), 1000.0);
        assert_eq!(ticker_x(1000.0, 600.0, 5.0, 100.0), 500.0);
        assert!((ticker_x(1000.0, 600.0, 15.9, 100.0) + 590.0).abs() < 1e-6, "nearly gone: only 10 px of it is still on screen");
        assert_eq!(ticker_x(1000.0, 600.0, 16.0, 100.0), 1000.0, "and round again");
        assert!(ticker_x(0.0, 0.0, 3.0, 100.0).is_finite());
    }
}
