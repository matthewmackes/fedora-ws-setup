//! Which server-held podcast episodes may be deleted (rule R-S4): finished, downloaded, not starred, and older than the retention period.

use crate::backend::subsonic::ServerEpisode;
use std::collections::BTreeSet;

pub const DEFAULT_DAYS: i64 = 7;
/// Never more than this many in one sweep: a wrong guess costs a few episodes, not a library.
pub const MAX_PER_SWEEP: usize = 5;

/// The episode ids to delete. `played` holds ids as the TV records them (`pc:<id>` or the bare id); `starred` holds server ids.
pub fn deletable(eps: &[ServerEpisode], played: &BTreeSet<String>, starred: &BTreeSet<String>, now: i64, days: i64) -> Vec<String> {
    if days <= 0 {
        return Vec::new();
    }
    let cutoff = now - days * 86_400;
    let mut out: Vec<String> = eps
        .iter()
        .filter(|e| e.status == "completed" && e.published > 0 && e.published < cutoff)
        .filter(|e| played.contains(&format!("pc:{}", e.id)) || played.contains(&e.id))
        .filter(|e| !starred.contains(&e.id) && (e.stream_id.is_empty() || !starred.contains(&e.stream_id)))
        .map(|e| e.id.clone())
        .collect();
    out.sort();
    out.truncate(MAX_PER_SWEEP);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ep(id: &str, status: &str, age_days: i64) -> ServerEpisode {
        ServerEpisode { id: id.into(), stream_id: String::new(), status: status.into(), published: 1_000_000_000 - age_days * 86_400 }
    }
    fn set(v: &[&str]) -> BTreeSet<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn only_finished_downloaded_old_unstarred_episodes_qualify() {
        let eps = [ep("1", "completed", 10), ep("2", "completed", 3), ep("3", "new", 10), ep("4", "completed", 10), ep("5", "completed", 10)];
        let played = set(&["pc:1", "pc:2", "pc:3", "5"]);
        let starred = set(&["5"]);
        assert_eq!(deletable(&eps, &played, &starred, 1_000_000_000, 7), ["1"], "2 is too new, 3 not downloaded, 4 unplayed, 5 starred");
    }

    #[test]
    fn a_zero_retention_deletes_nothing_and_a_sweep_is_capped() {
        let eps: Vec<_> = (0..9).map(|i| ep(&i.to_string(), "completed", 30)).collect();
        let played: BTreeSet<String> = (0..9).map(|i| format!("pc:{i}")).collect();
        assert!(deletable(&eps, &played, &set(&[]), 1_000_000_000, 0).is_empty());
        assert_eq!(deletable(&eps, &played, &set(&[]), 1_000_000_000, 7).len(), MAX_PER_SWEEP);
    }
}
