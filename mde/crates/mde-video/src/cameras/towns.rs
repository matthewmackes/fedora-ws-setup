//! Place names for the WNY Now map (W970): the towns and villages on the US side of the area, with
//! the biggest shown when zoomed out and smaller ones appearing as you zoom in. Data:
//! `data/cameras/towns.json`, built by `tools/build_towns.py` from OpenStreetMap (ODbL).

use super::geo::LatLon;
use super::scope::Scope;
use serde::Deserialize;
use std::sync::OnceLock;

const TOWNS_JSON: &str = include_str!("../../data/cameras/towns.json");

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Town {
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    /// "city", "town" or "village".
    pub place: String,
    pub pop: Option<u32>,
    /// 1 (50,000 and up) to 4 (small places).
    pub tier: u8,
}

#[derive(Deserialize)]
struct File {
    towns: Vec<Town>,
}

/// All towns, biggest first.
pub fn all() -> &'static [Town] {
    static T: OnceLock<Vec<Town>> = OnceLock::new();
    T.get_or_init(|| serde_json::from_str::<File>(TOWNS_JSON).expect("towns.json").towns)
}

/// The highest tier number shown at a view radius: only the big places when zoomed out, everything at
/// the closest zoom. Thresholds sit between the zoom steps so a half-eased zoom does not flicker.
pub fn max_tier(view_miles: f64) -> u8 {
    if view_miles >= 35.0 {
        2
    } else if view_miles >= 12.0 {
        3
    } else {
        4
    }
}

/// Label size in px at 1080p: the big places are a little larger.
pub fn font_px(tier: u8) -> f64 {
    match tier {
        1 => 20.0,
        2 => 17.0,
        3 => 15.0,
        _ => 13.0,
    }
}

/// Rank within the town class (see `placer::Item::ranked`): bigger places first.
pub fn rank(t: &Town) -> i32 {
    (5 - t.tier as i32) * 20 + (t.pop.unwrap_or(0) / 20_000).min(19) as i32
}

impl Town {
    pub fn pos(&self) -> LatLon {
        LatLon { lat: self.lat, lon: self.lon }
    }
}

/// The towns to label at this zoom that are on the window (with `margin`) and inside the 60-mile
/// area where the map still has data, biggest first.
pub fn visible(scope: &Scope, margin: f64) -> Vec<&'static Town> {
    let tier = max_tier(scope.miles);
    all()
        .iter()
        .filter(|t| t.tier <= tier)
        .filter(|t| {
            let (x, y) = scope.to_px(t.pos());
            scope.on_window(x, y, -margin) && super::geo::miles_between(super::geo::BUFFALO, t.pos()) <= 60.0
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cameras::terrain;

    fn find(name: &str) -> &'static Town {
        all().iter().find(|t| t.name == name).unwrap_or_else(|| panic!("{name} is in the data"))
    }

    #[test]
    fn the_big_places_around_buffalo_are_there_with_sensible_tiers() {
        assert_eq!(find("Buffalo").tier, 1);
        assert_eq!(find("Niagara Falls").tier, 2);
        assert_eq!(find("Lockport").tier, 2);
        assert_eq!(find("Dunkirk").tier, 3);
        assert!(all().len() > 100);
        // Sorted biggest first.
        assert!(all().windows(2).all(|w| w[0].tier <= w[1].tier));
        for t in all() {
            assert!((1..=4).contains(&t.tier) && !t.name.is_empty());
            let expect = match t.pop {
                Some(p) if p >= 50_000 => 1,
                Some(p) if p >= 15_000 => 2,
                Some(p) if p >= 5_000 => 3,
                Some(_) => 4,
                None => if t.place == "village" { 4 } else { 3 },
            };
            assert_eq!(t.tier, expect, "{} pop {:?}", t.name, t.pop);
        }
    }

    #[test]
    fn only_us_places_are_bundled_canada_is_left_blank() {
        for t in all() {
            assert!(!terrain::get().is_canada(t.pos()), "{} is on the Canadian side", t.name);
            assert!(terrain::get().is_us(t.pos()), "{} is not on US land", t.name);
        }
        assert!(all().iter().all(|t| t.name != "Fort Erie" && t.name != "St. Catharines"));
    }

    #[test]
    fn more_places_appear_as_you_zoom_in_and_each_zoom_keeps_the_ones_before_it() {
        let w = 1280.0;
        let at = |m: f64| visible(&Scope::new(w, 720.0, m), 10.0).iter().map(|t| t.name.clone()).collect::<Vec<_>>();
        let (far, mid, near) = (at(50.0), at(25.0), at(5.0));
        assert!(far.contains(&"Buffalo".to_string()) && far.contains(&"Niagara Falls".to_string()), "{far:?}");
        assert!(!far.contains(&"Dunkirk".to_string()), "a tier-3 town is not shown at 50 mi");
        assert!(mid.len() > far.len() || far.len() > 10, "{} vs {}", far.len(), mid.len());
        // The set only grows as the view narrows, except for places that fall off the window.
        let (m50, m10) = (max_tier(50.0), max_tier(10.0));
        assert!(m10 > m50 && max_tier(5.0) == 4 && max_tier(25.0) == 3);
        assert!(!near.is_empty());
        for t in visible(&Scope::new(w, 720.0, 25.0), 10.0) {
            assert!(t.tier <= 3);
        }
    }

    #[test]
    fn bigger_places_rank_above_smaller_ones_and_never_leave_the_class_range() {
        let ranks: Vec<i32> = all().iter().map(rank).collect();
        assert!(ranks.iter().all(|r| (0..=99).contains(r)), "{ranks:?}");
        assert!(rank(find("Buffalo")) > rank(find("Niagara Falls")));
        assert!(rank(find("Niagara Falls")) > rank(find("Dunkirk")));
        assert!(font_px(1) > font_px(2) && font_px(2) > font_px(3) && font_px(3) > font_px(4));
    }
}
