//! Empty, loading and offline states (W1135): the same words and the same icon wherever a screen has nothing to show, so
//! Video, Music, Home and Settings read as one product. Pure: a screen says *why* it is empty, this says what to show.

/// Why a screen has nothing to list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// Waiting for an answer (a spinner, not a message).
    Loading,
    /// Nothing has been added yet (no servers, no favourites).
    NothingYet,
    /// A search or filter matched nothing.
    NoMatches,
    /// The source cannot be reached; stored copies, if any, are still listed elsewhere.
    Offline,
    /// The source answered with an error.
    Failed,
    /// Signed in but the library is empty.
    EmptyLibrary,
    /// This restricted profile may not see it.
    Restricted,
}

/// What to draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Empty {
    /// A Material icon name (see [`crate::material`]); `None` for the spinner.
    pub icon: Option<&'static str>,
    pub spinner: bool,
    pub title: String,
    /// A line that says what the viewer can do about it, or nothing.
    pub hint: Option<String>,
}

/// The wording for a screen about `what` (a plural noun like "movies" or "albums"). `query` is the search text for
/// [`Why::NoMatches`]. Titles never end in a full stop and never blame the viewer.
pub fn describe(why: Why, what: &str, query: Option<&str>) -> Empty {
    let e = |icon: Option<&'static str>, spinner: bool, title: String, hint: Option<&str>| Empty { icon, spinner, title, hint: hint.map(String::from) };
    match why {
        Why::Loading => e(None, true, format!("Loading {what}"), None),
        Why::NothingYet => e(Some("add"), false, format!("No {what} yet"), Some("Press Menu to add some")),
        Why::NoMatches => {
            let q = query.map(str::trim).filter(|q| !q.is_empty());
            e(Some("search"), false, match q {
                Some(q) => format!("No {what} match \u{201C}{q}\u{201D}"),
                None => format!("No {what} found"),
            }, Some("Try fewer or different words"))
        }
        Why::Offline => e(Some("wifi_off"), false, format!("Can\u{2019}t reach your {what} right now"), Some("Check the network in Settings. Kept copies still play")),
        Why::Failed => e(Some("error"), false, format!("Couldn\u{2019}t load {what}"), Some("Press OK to try again")),
        Why::EmptyLibrary => e(Some("folder_open"), false, format!("Your library has no {what}"), Some("Add some on your server, then refresh")),
        Why::Restricted => e(Some("lock"), false, format!("{} isn\u{2019}t available on this profile", capitalise(what)), None),
    }
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_reason_has_words_and_loading_is_a_spinner_with_no_icon() {
        for why in [Why::Loading, Why::NothingYet, Why::NoMatches, Why::Offline, Why::Failed, Why::EmptyLibrary, Why::Restricted] {
            let d = describe(why, "movies", Some("x"));
            assert!(!d.title.is_empty() && !d.title.ends_with('.'), "{why:?}: {}", d.title);
            assert_eq!(d.spinner, why == Why::Loading);
            assert_eq!(d.icon.is_none(), why == Why::Loading, "{why:?}");
        }
        assert_eq!(describe(Why::Loading, "albums", None).title, "Loading albums");
    }

    #[test]
    fn a_search_that_found_nothing_quotes_the_words_and_copes_with_blank_input() {
        assert_eq!(describe(Why::NoMatches, "channels", Some("bbc")).title, "No channels match \u{201C}bbc\u{201D}");
        assert_eq!(describe(Why::NoMatches, "channels", Some("  ")).title, "No channels found");
        assert_eq!(describe(Why::NoMatches, "channels", None).title, "No channels found");
    }

    #[test]
    fn offline_points_at_settings_and_says_kept_copies_still_play_and_the_icons_exist_in_the_material_set() {
        let d = describe(Why::Offline, "servers", None);
        assert!(d.hint.as_deref().unwrap().contains("Settings") && d.hint.unwrap().contains("Kept copies still play"));
        assert_eq!(describe(Why::Restricted, "settings", None).title, "Settings isn\u{2019}t available on this profile");
        let names = crate::material::names();
        for why in [Why::NothingYet, Why::NoMatches, Why::Offline, Why::Failed, Why::EmptyLibrary, Why::Restricted] {
            let icon = describe(why, "x", None).icon.unwrap();
            assert!(names.contains(&icon), "{icon} is not in the shared icon set ({why:?})");
        }
    }
}
