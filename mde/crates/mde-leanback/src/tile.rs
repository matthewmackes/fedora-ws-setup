//! One tile and one shelf for every Lean Back screen (W1128): Home rows, Search results, Browse grids, the
//! "On this box" shelf. Video and Music each had their own `Tile`; this is their superset so a shelf can mix
//! a movie, an album and a radio station and the rail, search and focus panel treat them alike.
//!
//! The apps convert into these with `into_shared()`; replacing their private structs outright follows with
//! the host integration (W1124c). Pure data and small helpers (R5).

use crate::brand::Brand;

/// What a tile opens, so the host can pick a detail screen (W1144) and a badge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TileKind {
    #[default]
    Other,
    Movie,
    Series,
    Episode,
    Channel,
    Video,
    Album,
    Artist,
    Playlist,
    Track,
    Station,
    Podcast,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Tile {
    /// Which server or source owns it (`jellyfin:abc`, `pluto`, `youtube`); empty when there is only one.
    pub backend_id: String,
    pub id: String,
    pub kind: TileKind,
    pub title: String,
    pub subtitle: String,
    pub art_url: Option<String>,
    pub fanart_url: Option<String>,
    pub summary: String,
    /// 0.0-1.0 watched or played fraction (Continue rows).
    pub progress: Option<f32>,
    pub live: bool,
    /// Source badge text (Q32), e.g. `LIB`, `YT`.
    pub badge: Option<String>,
    /// Format badges: DVD, 4K, HDR, FLAC...
    pub brands: Vec<Brand>,
    /// A copy is stored on this box (the media cache, W1187).
    pub on_this_box: bool,
}

impl Tile {
    /// A key unique across sources: `backend_id:id`, or just `id` when there is no backend.
    pub fn key(&self) -> String {
        if self.backend_id.is_empty() {
            self.id.clone()
        } else {
            format!("{}:{}", self.backend_id, self.id)
        }
    }

    /// The badges to draw, at most `limit`: "On this box" first when a copy is stored, then the format badges in their order,
    /// each label once.
    pub fn badges(&self, limit: usize) -> Vec<Brand> {
        let mut out: Vec<Brand> = Vec::new();
        if self.on_this_box {
            out.push(crate::brand::ON_THIS_BOX);
        }
        for b in &self.brands {
            if !out.iter().any(|o| o.label == b.label) {
                out.push(*b);
            }
        }
        out.truncate(limit);
        out
    }

    /// Progress clamped to 0..=1 and ignoring NaN, for drawing a bar.
    pub fn progress_fraction(&self) -> Option<f32> {
        self.progress.filter(|p| p.is_finite()).map(|p| p.clamp(0.0, 1.0))
    }
}

/// One row on Home: a title and its tiles.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Shelf {
    pub id: String,
    pub title: String,
    pub tiles: Vec<Tile>,
}

impl Shelf {
    pub fn new(id: &str, title: &str, tiles: Vec<Tile>) -> Self {
        Self { id: id.into(), title: title.into(), tiles }
    }

    pub fn is_empty(&self) -> bool {
        self.tiles.is_empty()
    }

    /// Keep at most `n` tiles (a shelf is a glance, not a library).
    pub fn limited(mut self, n: usize) -> Self {
        self.tiles.truncate(n);
        self
    }

    /// The tile with this key, for opening it from the focus node.
    pub fn find(&self, key: &str) -> Option<&Tile> {
        self.tiles.iter().find(|t| t.key() == key)
    }
}

/// Shelves worth showing: empty ones are dropped, order kept.
pub fn visible(shelves: Vec<Shelf>) -> Vec<Shelf> {
    shelves.into_iter().filter(|s| !s.is_empty()).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_stored_copy_gets_the_on_this_box_badge_first_and_the_limit_and_duplicates_are_respected() {
        use crate::brand::{brand_for, Family, ON_THIS_BOX};
        let fmt = |n: &str| brand_for(n).unwrap();
        let mut t = Tile { brands: vec![fmt("4K"), fmt("HDR10"), fmt("4K")], ..Default::default() };
        assert_eq!(t.badges(5).iter().map(|b| b.label).collect::<Vec<_>>(), ["4K", "HDR10"], "no badge twice, none for a copy that is not stored");
        t.on_this_box = true;
        assert_eq!(t.badges(5).iter().map(|b| b.label).collect::<Vec<_>>(), ["On this box", "4K", "HDR10"]);
        assert_eq!(t.badges(2).iter().map(|b| b.label).collect::<Vec<_>>(), ["On this box", "4K"], "the limit cuts the formats, never the location");
        assert_eq!(t.badges(0).len(), 0);
        assert_eq!(ON_THIS_BOX.family, Family::Local);
        assert_eq!(ON_THIS_BOX.css_classes(), ["lb-badge", "lb-fmt", "lb-fmt-local"]);
        assert!(crate::brand::css().contains(".lb-fmt-local") && Family::Local.icon_name().ends_with("-symbolic"));
        assert_eq!(Family::Local.key(), "local");
    }

    use super::*;

    fn tile(backend: &str, id: &str) -> Tile {
        Tile { backend_id: backend.into(), id: id.into(), title: id.into(), ..Default::default() }
    }

    #[test]
    fn keys_are_unique_across_sources() {
        assert_eq!(tile("jf:1", "42").key(), "jf:1:42");
        assert_eq!(tile("", "42").key(), "42");
        assert_ne!(tile("jf:1", "42").key(), tile("pluto", "42").key());
    }

    #[test]
    fn progress_is_clamped_and_nan_is_ignored() {
        let mut t = tile("", "a");
        assert_eq!(t.progress_fraction(), None);
        t.progress = Some(1.7);
        assert_eq!(t.progress_fraction(), Some(1.0));
        t.progress = Some(-0.2);
        assert_eq!(t.progress_fraction(), Some(0.0));
        t.progress = Some(f32::NAN);
        assert_eq!(t.progress_fraction(), None);
        t.progress = Some(0.4);
        assert_eq!(t.progress_fraction(), Some(0.4));
    }

    #[test]
    fn a_shelf_limits_finds_and_empty_ones_are_hidden() {
        let s = Shelf::new("recent", "Recently added", (0..30).map(|i| tile("", &i.to_string())).collect()).limited(20);
        assert_eq!(s.tiles.len(), 20);
        assert_eq!(s.find("7").map(|t| t.title.as_str()), Some("7"));
        assert!(s.find("29").is_none(), "cut off by the limit");
        let shown = visible(vec![Shelf::new("a", "A", vec![]), s.clone(), Shelf::new("b", "B", vec![])]);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].id, "recent");
    }

    #[test]
    fn a_shelf_can_mix_kinds_from_different_apps() {
        let mut movie = tile("jf:1", "m");
        movie.kind = TileKind::Movie;
        let mut album = tile("nd:2", "a");
        album.kind = TileKind::Album;
        album.on_this_box = true;
        let shelf = Shelf::new("continue", "Continue", vec![movie, album]);
        assert_eq!(shelf.tiles.iter().map(|t| t.kind).collect::<Vec<_>>(), [TileKind::Movie, TileKind::Album]);
        assert!(shelf.tiles[1].on_this_box && !shelf.tiles[0].on_this_box);
    }
}
