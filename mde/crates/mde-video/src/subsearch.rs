//! Online subtitle search through the Jellyfin server's own subtitle provider (W752), so no separate
//! account or key lives in this app. Searching is read-only; downloading asks the server to save the
//! chosen subtitle beside the media, which is the only server write and only on an explicit click.

use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub struct SubResult {
    pub id: String,
    pub name: String,
    pub provider: String,
    pub format: String,
    pub rating: f32,
    pub downloads: u64,
    pub hash_match: bool,
    pub hearing_impaired: bool,
    pub forced: bool,
    pub machine_translated: bool,
}

pub fn parse_results(v: &Value) -> Vec<SubResult> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|r| {
                    Some(SubResult {
                        id: r["Id"].as_str()?.to_string(),
                        name: r["Name"].as_str().unwrap_or("Subtitle").to_string(),
                        provider: r["ProviderName"].as_str().unwrap_or("").to_string(),
                        format: r["Format"].as_str().unwrap_or("srt").to_string(),
                        rating: r["CommunityRating"].as_f64().unwrap_or(0.0) as f32,
                        downloads: r["DownloadCount"].as_u64().unwrap_or(0),
                        hash_match: r["IsHashMatch"].as_bool().unwrap_or(false),
                        hearing_impaired: r["HearingImpaired"].as_bool().unwrap_or(false),
                        forced: r["Forced"].as_bool().unwrap_or(false),
                        machine_translated: r["MachineTranslated"].as_bool().unwrap_or(false) || r["AiTranslated"].as_bool().unwrap_or(false),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Best first: an exact file-hash match, then human over machine translation, then rating, then downloads.
/// Forced-only tracks sink (they are partial), as do machine translations.
pub fn rank(mut r: Vec<SubResult>) -> Vec<SubResult> {
    r.sort_by(|a, b| {
        b.hash_match
            .cmp(&a.hash_match)
            .then(a.forced.cmp(&b.forced))
            .then(a.machine_translated.cmp(&b.machine_translated))
            .then(b.rating.partial_cmp(&a.rating).unwrap_or(std::cmp::Ordering::Equal))
            .then(b.downloads.cmp(&a.downloads))
    });
    r
}

/// Normalise a language to the three-letter code the server expects ("en" → "eng").
pub fn lang3(s: &str) -> String {
    match s.trim().to_lowercase().as_str() {
        "en" | "english" => "eng",
        "fr" | "french" => "fre",
        "de" | "german" => "ger",
        "es" | "spanish" => "spa",
        "it" | "italian" => "ita",
        "pt" | "portuguese" => "por",
        "ja" | "japanese" => "jpn",
        "nl" | "dutch" => "dut",
        "" => "eng",
        other => return other.chars().take(3).collect(),
    }
    .to_string()
}

pub fn search_path(item_id: &str, lang: &str) -> String {
    format!("/Items/{item_id}/RemoteSearch/Subtitles/{}", lang3(lang))
}

pub fn download_path(item_id: &str, subtitle_id: &str) -> String {
    // The id is opaque and may contain characters that need escaping in a path segment.
    let enc: String = subtitle_id.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    format!("/Items/{item_id}/RemoteSearch/Subtitles/{enc}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(id: &str, rating: f32, dl: u64) -> SubResult {
        SubResult { id: id.into(), name: id.into(), provider: "p".into(), format: "srt".into(), rating, downloads: dl, hash_match: false, hearing_impaired: false, forced: false, machine_translated: false }
    }

    #[test]
    fn results_parse_and_skip_entries_without_an_id_and_ranking_prefers_hash_matches_then_human_then_ratin() {
        // Merged from `results_parse_and_skip_entries_without_an_id` and `ranking_prefers_hash_matches_then_human_then_rating_and_demotes_forced`; each runs in its own closure.
        (|| {
        let v = serde_json::json!([{"Id":"a","Name":"A.srt","ProviderName":"OpenSubtitles","Format":"srt","CommunityRating":8.5,"DownloadCount":10,"IsHashMatch":true,"AiTranslated":true},{"Name":"no id"}]);
        let p = parse_results(&v);
        assert_eq!(p.len(), 1);
        assert!(p[0].hash_match && p[0].machine_translated && p[0].rating == 8.5 && p[0].provider == "OpenSubtitles");
        assert!(parse_results(&serde_json::json!({})).is_empty());
    })();
        (|| {
        let mut hash = r("hash", 1.0, 1);
        hash.hash_match = true;
        let mut machine = r("machine", 10.0, 99999);
        machine.machine_translated = true;
        let mut forced = r("forced", 10.0, 99999);
        forced.forced = true;
        let ids: Vec<String> = rank(vec![machine, r("low", 5.0, 5), forced, r("popular", 8.0, 500), hash, r("popular-less", 8.0, 50)]).into_iter().map(|x| x.id).collect();
        assert_eq!(ids, ["hash", "popular", "popular-less", "low", "machine", "forced"], "hash match first, then rating, then machine translations, forced-only last");
    })();
    }

    #[test]
    fn languages_and_paths() {
        assert_eq!((lang3("en").as_str(), lang3("French").as_str(), lang3("").as_str(), lang3("swe").as_str()), ("eng", "fre", "eng", "swe"));
        assert_eq!(search_path("abc", "en"), "/Items/abc/RemoteSearch/Subtitles/eng");
        assert_eq!(download_path("abc", "e0a_srt-eng-12/3"), "/Items/abc/RemoteSearch/Subtitles/e0a_srt-eng-12%2F3");
    }
}
