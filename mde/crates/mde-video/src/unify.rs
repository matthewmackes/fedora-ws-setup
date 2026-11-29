//! W717: one entry per title across servers, with a version picker.

use crate::model::{Item, ItemKind, MediaSummary};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub struct Version {
    pub backend_id: String,
    pub item_id: String,
    pub media: MediaSummary,
    /// Set by the caller from `is_lan_host(server_url)`.
    pub on_lan: bool,
}

#[derive(Debug, Clone)]
pub struct Merged {
    pub item: Item,
    pub versions: Vec<Version>,
}

fn norm_title(t: &str) -> String {
    t.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

/// Provider ids beat titles; titles need a year (or SxxEyy) so remakes do not collide.
pub fn match_key(it: &Item) -> String {
    for p in ["Tmdb", "Imdb", "Tvdb"] {
        if let Some(id) = it.provider_ids.get(p).filter(|v| !v.is_empty()) {
            let kind = if it.kind == ItemKind::Episode { "ep" } else { "t" };
            // Episodes share the series' provider id space: add the numbering.
            return match (it.kind, it.season_number, it.episode_number) {
                (ItemKind::Episode, Some(s), Some(e)) => format!("{p}:{id}:{kind}:{s}x{e}"),
                _ => format!("{p}:{id}:{kind}"),
            };
        }
    }
    match (it.kind, &it.series_name, it.season_number, it.episode_number) {
        (ItemKind::Episode, Some(show), Some(s), Some(e)) => format!("ep:{}:{s}x{e}", norm_title(show)),
        _ => format!("t:{}:{}", norm_title(&it.title), it.year.map(|y| y.to_string()).unwrap_or_default()),
    }
}

/// Higher is better: LAN, then resolution, then bitrate. `last_choice` always wins.
pub fn version_rank(v: &Version, last_choice: Option<&str>) -> (bool, bool, u32, u64) {
    (
        last_choice == Some(v.backend_id.as_str()),
        v.on_lan,
        v.media.height.unwrap_or(0),
        v.media.bitrate.unwrap_or(0),
    )
}

/// Merge items from several backends, keeping first-seen order. `on_lan` maps a backend id to LAN-ness.
pub fn merge(items: Vec<Item>, on_lan: &dyn Fn(&str) -> bool, last_choice: Option<&str>) -> Vec<Merged> {
    let mut order: Vec<String> = Vec::new();
    let mut groups: BTreeMap<String, Vec<Item>> = BTreeMap::new();
    for it in items {
        let k = match_key(&it);
        if !groups.contains_key(&k) {
            order.push(k.clone());
        }
        groups.entry(k).or_default().push(it);
    }
    order
        .into_iter()
        .filter_map(|k| {
            let group = groups.remove(&k)?;
            let mut versions: Vec<Version> = group
                .iter()
                .map(|i| Version { backend_id: i.backend_id.clone(), item_id: i.id.clone(), media: i.media.clone(), on_lan: on_lan(&i.backend_id) })
                .collect();
            versions.sort_by(|a, b| version_rank(b, last_choice).cmp(&version_rank(a, last_choice)));
            // Present the best version's item, but keep the richest metadata around.
            let best_id = (&versions[0].backend_id, &versions[0].item_id);
            let mut item = group.iter().find(|i| (&i.backend_id, &i.id) == best_id).cloned()?;
            if item.overview.is_empty() {
                if let Some(o) = group.iter().map(|i| &i.overview).find(|o| !o.is_empty()) {
                    item.overview = o.clone();
                }
            }
            item.resume_secs = group.iter().map(|i| i.resume_secs).max().unwrap_or(0);
            item.played = group.iter().any(|i| i.played);
            Some(Merged { item, versions })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn movie(backend: &str, id: &str, title: &str, year: i32, height: u32) -> Item {
        Item { id: id.into(), backend_id: backend.into(), kind: ItemKind::Movie, title: title.into(), year: Some(year), media: MediaSummary { height: Some(height), ..Default::default() }, ..Default::default() }
    }

    #[test]
    fn same_film_on_two_servers_is_one_entry_with_two_versions_and_lan_beats_resolution_and_last_choice_beats_both() {
        // Merged from `same_film_on_two_servers_is_one_entry_with_two_versions` and `lan_beats_resolution_and_last_choice_beats_both`; each runs in its own closure.
        (|| {
        let m = merge(vec![movie("a", "1", "Sintel", 2010, 1080), movie("b", "9", "SINTEL!", 2010, 2160)], &|_| true, None);
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].versions.len(), 2);
        assert_eq!(m[0].versions[0].backend_id, "b", "higher resolution ranks first");
    })();
        (|| {
        let items = vec![movie("lan", "1", "X", 2000, 720), movie("wan", "2", "X", 2000, 2160)];
        let m = merge(items.clone(), &|b| b == "lan", None);
        assert_eq!(m[0].versions[0].backend_id, "lan");
        let m = merge(items, &|b| b == "lan", Some("wan"));
        assert_eq!(m[0].versions[0].backend_id, "wan", "the user's last pick wins");
    })();
    }

    #[test]
    fn remakes_do_not_collide_and_provider_ids_match_across_different_titles() {
        // Merged from `remakes_do_not_collide` and `provider_ids_match_across_different_titles`; each runs in its own closure.
        (|| {
        let m = merge(vec![movie("a", "1", "Dune", 1984, 480), movie("a", "2", "Dune", 2021, 2160)], &|_| true, None);
        assert_eq!(m.len(), 2);
    })();
        (|| {
        let mut a = movie("a", "1", "Léon", 1994, 1080);
        let mut b = movie("b", "2", "Leon: The Professional", 1994, 1080);
        a.provider_ids.insert("Imdb".into(), "tt0110413".into());
        b.provider_ids.insert("Imdb".into(), "tt0110413".into());
        assert_eq!(merge(vec![a, b], &|_| true, None).len(), 1);
    })();
    }

    #[test]
    fn episodes_match_by_show_and_numbering_not_title_and_merged_item_keeps_the_furthest_resume_and_any_watched_flag() {
        // Merged from `episodes_match_by_show_and_numbering_not_title` and `merged_item_keeps_the_furthest_resume_and_any_watched_flag`; each runs in its own closure.
        (|| {
        let ep = |b: &str, s: u32, e: u32| Item { id: format!("{b}{s}{e}"), backend_id: b.into(), kind: ItemKind::Episode, title: "Pilot".into(), series_name: Some("The Show".into()), season_number: Some(s), episode_number: Some(e), ..Default::default() };
        let m = merge(vec![ep("a", 1, 1), ep("b", 1, 1), ep("a", 1, 2)], &|_| true, None);
        assert_eq!(m.len(), 2, "S1E1 merges, S1E2 stays separate");
    })();
        (|| {
        let mut a = movie("a", "1", "Y", 2001, 1080);
        let mut b = movie("b", "2", "Y", 2001, 720);
        a.resume_secs = 100;
        b.resume_secs = 900;
        b.played = true;
        b.overview = "plot".into();
        let m = merge(vec![a, b], &|_| true, None);
        assert_eq!((m[0].item.resume_secs, m[0].item.played, m[0].item.overview.as_str()), (900, true, "plot"));
    })();
    }

    #[test]
    fn first_seen_order_is_stable() {
        let m = merge(vec![movie("a", "1", "B", 1, 1), movie("a", "2", "A", 1, 1), movie("b", "3", "B", 1, 1)], &|_| true, None);
        assert_eq!(m.iter().map(|x| x.item.title.as_str()).collect::<Vec<_>>(), vec!["B", "A"]);
    }
}
