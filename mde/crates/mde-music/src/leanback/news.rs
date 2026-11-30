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
}
