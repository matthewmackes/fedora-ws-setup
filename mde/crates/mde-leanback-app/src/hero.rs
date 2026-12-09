//! The Hero at the top of the TV page: this year's new series that Sonarr does not have yet, one big banner at a time. OK opens the
//! show's request page, Green adds it to Sonarr, and a show leaves the list as soon as Sonarr has it (added here, on the request
//! page, or in Sonarr's own web page: the list is checked against Sonarr every time the page opens).
//!
//! The list comes from TVmaze (see `mde_media_core::tvmaze::new_shows`, kept for a day). Nothing is written anywhere except Sonarr,
//! and only by the Green key or the request page.

use leanback::screen::{Shelf, ShelfCard};
use mde_media_core::{arr, tvmaze::NewShow};
use std::sync::Mutex;

/// The marker title of the Hero's shelf (the painter draws a banner for it, not a row of cards).
pub const TITLE: &str = "\u{1}hero";
/// What a Hero card's `play` starts with; the rest is the TVDB id.
pub const PLAY_PREFIX: &str = "hero:";
/// How many shows the Hero holds.
pub const MAX: usize = 20;

#[derive(Default)]
struct Store {
    shows: Vec<NewShow>,
    loading: bool,
    /// The last thing a Green add said when it failed (shown in the banner until the next try).
    problem: Option<String>,
}

static STORE: Mutex<Store> = Mutex::new(Store { shows: Vec::new(), loading: false, problem: None });

/// Shows to offer: `list` (newest first) without what Sonarr already has, at most [`MAX`]. Pure.
pub fn offer(list: Vec<NewShow>, in_sonarr: &std::collections::HashSet<String>) -> Vec<NewShow> {
    list.into_iter().filter(|s| !in_sonarr.contains(&s.tvdb)).take(MAX).collect()
}

/// Fetch the list in the background (the page opens at once; the Hero appears when it is ready). With no Sonarr, or no network
/// and nothing cached, the Hero stays empty and the page looks as it always did.
pub fn start_load() {
    {
        let Ok(mut g) = STORE.lock() else { return };
        if g.loading {
            return;
        }
        g.loading = true;
    }
    std::thread::spawn(|| {
        let year = chrono::Local::now().format("%Y").to_string();
        let shows = (|| {
            let client = arr::Client::new(arr::Config::load(&arr::config_path()));
            let have = client.sonarr_tvdb_ids().ok()?;
            let list = mde_media_core::tvmaze::new_shows(&year, 200).ok()?;
            Some(offer(list, &have))
        })()
        .unwrap_or_default();
        if let Ok(mut g) = STORE.lock() {
            g.shows = shows;
            g.loading = false;
        }
    });
}

pub fn shows() -> Vec<NewShow> {
    STORE.lock().map(|g| g.shows.clone()).unwrap_or_default()
}

pub fn get(tvdb: &str) -> Option<NewShow> {
    STORE.lock().ok()?.shows.iter().find(|s| s.tvdb == tvdb).cloned()
}

/// Take a show off the list (Sonarr has it now).
pub fn remove(tvdb: &str) {
    if let Ok(mut g) = STORE.lock() {
        g.shows.retain(|s| s.tvdb != tvdb);
    }
}

pub fn problem() -> Option<String> {
    STORE.lock().ok()?.problem.clone()
}

/// Add a show to Sonarr with the TV's usual request settings, in the background. It leaves the list when Sonarr says yes; if not,
/// the reason stays in the banner.
pub fn add(tvdb: &str) {
    if let Ok(mut g) = STORE.lock() {
        g.problem = None;
    }
    let tvdb = tvdb.to_string();
    std::thread::spawn(move || {
        let client = arr::Client::new(arr::Config::load(&arr::config_path()));
        match client.queue_show(&tvdb) {
            Ok(_) => remove(&tvdb),
            Err(e) => {
                if let Ok(mut g) = STORE.lock() {
                    g.problem = Some(format!("Sonarr: {e:#}"));
                }
            }
        }
    });
}

/// "Mar 4" from `2026-03-04`; the raw text when it is not a date.
pub fn short_date(iso: &str) -> String {
    chrono::NaiveDate::parse_from_str(iso, "%Y-%m-%d").map(|d| d.format("%b %-d").to_string()).unwrap_or_else(|_| iso.to_string())
}

/// "Premieres Dec 12", "Premieres today" or "Premiered Nov 27" for a date, as of `today`; the year is added when it is not this one.
pub fn premiere_text(iso: &str, today: chrono::NaiveDate) -> String {
    use chrono::Datelike;
    let Ok(d) = chrono::NaiveDate::parse_from_str(iso, "%Y-%m-%d") else { return format!("Premieres {iso}") };
    let when = if d.year() == today.year() { d.format("%b %-d").to_string() } else { d.format("%b %-d, %Y").to_string() };
    match d.cmp(&today) {
        std::cmp::Ordering::Equal => "Premieres today".to_string(),
        std::cmp::Ordering::Greater => format!("Premieres {when}"),
        std::cmp::Ordering::Less => format!("Premiered {when}"),
    }
}

/// The premiere line with the network after it.
pub fn premiere_line(iso: &str, network: &str, today: chrono::NaiveDate) -> String {
    format!("{}{}", premiere_text(iso, today), if network.is_empty() { String::new() } else { format!(" \u{b7} {network}") })
}

/// The Hero as a shelf (None when there is nothing to show).
pub fn shelf() -> Option<Shelf> {
    let shows = shows();
    if shows.is_empty() {
        return None;
    }
    let cards = shows
        .into_iter()
        .map(|s| ShelfCard { title: s.title, subtitle: premiere_line(&s.premiered, &s.network, chrono::Local::now().date_naive()), art_url: s.image, play: Some(format!("{PLAY_PREFIX}{}", s.tvdb)), ..Default::default() })
        .collect();
    Some(Shelf { title: TITLE.to_string(), cards, focus: None })
}

#[cfg(test)]
mod tests {
    #[test]
    fn premiere_wording_follows_today() {
        let d = |y, m, dd| chrono::NaiveDate::from_ymd_opt(y, m, dd).unwrap();
        let today = d(2026, 12, 8);
        assert_eq!(super::premiere_text("2026-12-12", today), "Premieres Dec 12");
        assert_eq!(super::premiere_text("2026-12-08", today), "Premieres today");
        assert_eq!(super::premiere_text("2026-11-27", today), "Premiered Nov 27");
        assert_eq!(super::premiere_text("2027-01-05", today), "Premieres Jan 5, 2027");
        assert_eq!(super::premiere_line("2026-11-26", "Citytv", today), "Premiered Nov 26 \u{b7} Citytv");
    }

    use super::*;

    fn show(tvdb: &str, date: &str) -> NewShow {
        NewShow { tvdb: tvdb.into(), title: format!("S{tvdb}"), premiered: date.into(), ..Default::default() }
    }

    #[test]
    fn what_sonarr_has_is_left_out_and_the_list_is_capped() {
        let have: std::collections::HashSet<String> = ["2".to_string()].into();
        let list = vec![show("1", "2026-05-01"), show("2", "2026-04-01"), show("3", "2026-03-01")];
        assert_eq!(offer(list, &have).iter().map(|s| s.tvdb.as_str()).collect::<Vec<_>>(), ["1", "3"]);
        let many: Vec<NewShow> = (0..50).map(|i| show(&format!("{}", i + 100), "2026-01-01")).collect();
        assert_eq!(offer(many, &Default::default()).len(), MAX);
    }

    #[test]
    fn dates_read_short_and_odd_text_passes_through() {
        assert_eq!(short_date("2026-03-04"), "Mar 4");
        assert_eq!(short_date("soon"), "soon");
    }

    #[test]
    fn a_show_leaves_the_list_when_removed_and_the_shelf_is_the_list() {
        if let Ok(mut g) = STORE.lock() {
            g.shows = vec![show("7", "2026-06-01"), show("8", "2026-05-01")];
        }
        let s = shelf().unwrap();
        assert_eq!((s.title.as_str(), s.cards.len(), s.cards[0].play.as_deref()), (TITLE, 2, Some("hero:7")));
        remove("7");
        assert_eq!(shows().iter().map(|s| s.tvdb.as_str()).collect::<Vec<_>>(), ["8"]);
        remove("8");
        assert!(shelf().is_none(), "no shows, no Hero");
    }
}
