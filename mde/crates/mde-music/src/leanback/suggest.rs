//! Type-ahead for Lean Back search (W1013): suggestions come from what is already loaded (artist, album, playlist, genre,
//! station and show names) and from your recent searches, so they appear instantly with no network call. An empty box
//! offers your recent searches; typing narrows to names that start with it, then names with a word that starts with it,
//! then names that contain it.

use std::collections::HashSet;

/// How many suggestions to offer at most.
pub const LIMIT: usize = 6;
/// How many recent searches to remember.
pub const KEEP_RECENT: usize = 8;

fn norm(s: &str) -> String {
    s.trim().to_lowercase()
}

pub fn suggest(query: &str, pool: &[String], recent: &[String]) -> Vec<String> {
    let q = norm(query);
    let mut out: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut add = |s: &String, out: &mut Vec<String>| {
        if out.len() < LIMIT && seen.insert(norm(s)) {
            out.push(s.clone());
        }
    };
    if q.is_empty() {
        for r in recent {
            add(r, &mut out);
        }
        return out;
    }
    // Your own recent searches that fit come first: you already wanted them once.
    for r in recent.iter().filter(|r| norm(r).starts_with(&q)) {
        add(r, &mut out);
    }
    for s in pool.iter().filter(|s| norm(s).starts_with(&q)) {
        add(s, &mut out);
    }
    for s in pool.iter().filter(|s| norm(s).split(|c: char| !c.is_alphanumeric()).any(|w| !w.is_empty() && w.starts_with(&q))) {
        add(s, &mut out);
    }
    for s in pool.iter().filter(|s| norm(s).contains(&q)) {
        add(s, &mut out);
    }
    out
}

/// The recent list after searching for `q`: newest first, each once, capped.
pub fn remember(recent: &[String], q: &str) -> Vec<String> {
    let q = q.trim();
    if q.is_empty() {
        return recent.to_vec();
    }
    let mut v = vec![q.to_string()];
    v.extend(recent.iter().filter(|r| norm(r) != norm(q)).cloned());
    v.truncate(KEEP_RECENT);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pool() -> Vec<String> {
        ["AC/DC", "Aerosmith", "Alice Cooper", "Amy Winehouse", "Back in Black", "The Allman Brothers Band", "Black Sabbath", "Black Keys"].iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn an_empty_box_offers_recent_searches_and_typing_narrows_by_prefix_then_word_then_substring() {
        let recent = vec!["jazz".to_string(), "Aerosmith".to_string()];
        assert_eq!(suggest("", &pool(), &recent), vec!["jazz", "Aerosmith"]);
        // "a": your recent "Aerosmith" first, then names that start with "a", then a word that starts with it, then names that contain it.
        assert_eq!(suggest("a", &pool(), &recent), vec!["Aerosmith", "AC/DC", "Alice Cooper", "Amy Winehouse", "The Allman Brothers Band", "Back in Black"]);
        // Prefix first, then a word that starts with it ("Black" in "Back in Black" and the bands), then plain substrings.
        let s = suggest("black", &pool(), &[]);
        assert_eq!(s, vec!["Black Sabbath", "Black Keys", "Back in Black"]);
        let s = suggest("band", &pool(), &[]);
        assert_eq!(s, vec!["The Allman Brothers Band"]);
        assert!(suggest("zzz", &pool(), &recent).is_empty());
    }

    #[test]
    fn suggestions_are_capped_unique_and_case_blind_and_recent_searches_are_remembered_newest_first() {
        let many: Vec<String> = (0..20).map(|i| format!("Artist {i}")).collect();
        assert_eq!(suggest("artist", &many, &[]).len(), LIMIT);
        let dup = vec!["Beatles".to_string(), "beatles".to_string(), "BEATLES".to_string()];
        assert_eq!(suggest("beat", &dup, &[]), vec!["Beatles"]);
        let r = remember(&["b".into(), "a".into()], "c");
        assert_eq!(r, vec!["c", "b", "a"]);
        let r = remember(&r, "B");
        assert_eq!(r, vec!["B", "c", "a"], "a repeat moves to the front, case-blind");
        assert_eq!(remember(&r, "  "), r);
        let long: Vec<String> = (0..20).map(|i| i.to_string()).collect();
        assert_eq!(remember(&long, "new").len(), KEEP_RECENT);
    }
}
