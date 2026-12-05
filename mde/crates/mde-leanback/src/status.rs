//! New / In Progress / Watched: the status every media card can carry, the rules that decide it, and its colours.
//!
//! * **New**: published or added in the last 14 days and not started.
//! * **In Progress**: started (at least 30 seconds, or 2 % of the length) and not yet at 90 %.
//! * **Watched**: marked so, or 90 % or more played (or the end reached).

/// The colours (Carbon support colours on the dark theme): New is blue, In Progress amber-gold, Watched green.
pub const NEW_COLOUR: &str = "#78a9ff";
pub const IN_PROGRESS_COLOUR: &str = "#f1c21b";
pub const WATCHED_COLOUR: &str = "#42be65";

/// How long an item counts as New, in days.
pub const NEW_DAYS: i64 = 14;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CardStatus {
    #[default]
    None,
    New,
    /// Percent played, 0 to 100.
    InProgress(u8),
    Watched,
}

impl CardStatus {
    pub fn colour(self) -> Option<&'static str> {
        match self {
            CardStatus::None => None,
            CardStatus::New => Some(NEW_COLOUR),
            CardStatus::InProgress(_) => Some(IN_PROGRESS_COLOUR),
            CardStatus::Watched => Some(WATCHED_COLOUR),
        }
    }

    /// The short word shown beside the badge ("New", "34%", "Watched").
    pub fn label(self) -> String {
        match self {
            CardStatus::None => String::new(),
            CardStatus::New => "New".into(),
            CardStatus::InProgress(p) => format!("{p}%"),
            CardStatus::Watched => "Watched".into(),
        }
    }
}

/// Decide an item's status.
/// * `age_days`: how long ago it was published or added (`None` when unknown).
/// * `position`, `duration`: seconds played and the length (0 when unknown).
/// * `marked_watched`: the viewer (or the server) says it is done.
pub fn status_for(age_days: Option<i64>, position: u64, duration: u64, marked_watched: bool) -> CardStatus {
    let fraction = if duration > 0 { position as f64 / duration as f64 } else { 0.0 };
    if marked_watched || (duration > 0 && fraction >= 0.90) {
        return CardStatus::Watched;
    }
    let started = position >= 30 || (duration > 0 && fraction >= 0.02);
    if started {
        let pct = if duration > 0 { (fraction * 100.0).round().clamp(1.0, 99.0) as u8 } else { 1 };
        return CardStatus::InProgress(pct);
    }
    if age_days.is_some_and(|d| (0..=NEW_DAYS).contains(&d)) {
        return CardStatus::New;
    }
    CardStatus::None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_means_recent_and_not_started() {
        assert_eq!(status_for(Some(3), 0, 3000, false), CardStatus::New);
        assert_eq!(status_for(Some(14), 0, 3000, false), CardStatus::New);
        assert_eq!(status_for(Some(15), 0, 3000, false), CardStatus::None, "older than 14 days");
        assert_eq!(status_for(None, 0, 3000, false), CardStatus::None, "age unknown");
        assert_eq!(status_for(Some(-1), 0, 3000, false), CardStatus::None, "a date in the future is not new");
    }

    #[test]
    fn started_from_30_seconds_or_two_percent_until_ninety_percent_is_in_progress() {
        assert_eq!(status_for(Some(2), 10, 3000, false), CardStatus::New, "10 s of 3000 s is not started (0.3 %)");
        assert_eq!(status_for(Some(2), 31, 3000, false), CardStatus::InProgress(1));
        assert_eq!(status_for(Some(2), 60, 3000, false), CardStatus::InProgress(2));
        assert_eq!(status_for(Some(40), 1500, 3000, false), CardStatus::InProgress(50), "old but started");
        assert_eq!(status_for(None, 45, 0, false), CardStatus::InProgress(1), "length unknown: 30 s is enough");
        assert_eq!(status_for(Some(2), 10, 100, false), CardStatus::InProgress(10), "a short item: 2 % applies");
    }

    #[test]
    fn ninety_percent_or_a_mark_is_watched_and_beats_everything() {
        assert_eq!(status_for(Some(1), 2700, 3000, false), CardStatus::Watched);
        assert_eq!(status_for(Some(1), 0, 3000, true), CardStatus::Watched);
        assert_eq!(status_for(Some(1), 3000, 3000, false), CardStatus::Watched);
        assert_eq!(status_for(Some(1), 2699, 3000, false), CardStatus::InProgress(90));
    }

    #[test]
    fn each_state_has_its_colour_and_word() {
        assert_eq!((CardStatus::New.colour(), CardStatus::InProgress(5).colour(), CardStatus::Watched.colour()), (Some("#78a9ff"), Some("#f1c21b"), Some("#42be65")));
        assert_eq!((CardStatus::None.colour(), CardStatus::None.label()), (None, String::new()));
        assert_eq!((CardStatus::InProgress(34).label(), CardStatus::Watched.label()), ("34%".to_string(), "Watched".to_string()));
    }
}
