//! Settings pages and deep links (W1156). Every page has a stable id, a label and a top-level category, and a
//! "reason" (no network, update ready, ...) maps to the page that fixes it, so a toast or the Now Playing chip
//! can take the viewer straight there: `Effect::Open(AppId::Settings, page.route())`.

use crate::screen::Route;

/// The left rail of Settings, in order (Q13, Q14).
pub const CATEGORIES: [&str; 11] = ["Network & Internet", "Display", "Sound", "Accounts & Servers", "System", "Remotes & Accessories", "Apps", "Storage", "Caching", "Back End Stack", "Privacy & Security"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Page {
    Network,
    Display,
    Sound,
    Accounts,
    System,
    Update,
    About,
    Diagnostics,
    Remotes,
    Phones,
    Apps,
    Storage,
    Caching,
    Media,
    Privacy,
}

impl Page {
    pub const ALL: [Page; 15] = [Page::Network, Page::Display, Page::Sound, Page::Accounts, Page::System, Page::Update, Page::About, Page::Diagnostics, Page::Remotes, Page::Phones, Page::Apps, Page::Storage, Page::Caching, Page::Media, Page::Privacy];

    pub fn id(self) -> &'static str {
        match self {
            Page::Network => "network",
            Page::Display => "display",
            Page::Sound => "sound",
            Page::Accounts => "accounts",
            Page::System => "system",
            Page::Update => "update",
            Page::About => "about",
            Page::Diagnostics => "diagnostics",
            Page::Remotes => "remotes",
            Page::Phones => "phones",
            Page::Apps => "apps",
            Page::Storage => "storage",
            Page::Caching => "caching",
            Page::Media => "media",
            Page::Privacy => "privacy",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Page::Network => "Network",
            Page::Display => "Display",
            Page::Sound => "Sound",
            Page::Accounts => "Accounts & Servers",
            Page::System => "System",
            Page::Update => "Updates",
            Page::About => "About",
            Page::Diagnostics => "Diagnostics",
            Page::Remotes => "Remotes",
            Page::Phones => "Phones",
            Page::Apps => "Apps",
            Page::Storage => "Storage",
            Page::Caching => "Caching",
            Page::Media => "Back End Stack",
            Page::Privacy => "Privacy & Security",
        }
    }

    /// The rail category this page lives under.
    pub fn category(self) -> &'static str {
        match self {
            Page::Network => CATEGORIES[0],
            Page::Display => CATEGORIES[1],
            Page::Sound => CATEGORIES[2],
            Page::Accounts => CATEGORIES[3],
            Page::System | Page::Update | Page::About | Page::Diagnostics => CATEGORIES[4],
            Page::Remotes | Page::Phones => CATEGORIES[5],
            Page::Apps => CATEGORIES[6],
            Page::Storage => CATEGORIES[7],
            Page::Caching => CATEGORIES[8],
            Page::Media => CATEGORIES[9],
            Page::Privacy => CATEGORIES[10],
        }
    }

    pub fn parse(id: &str) -> Option<Page> {
        Page::ALL.into_iter().find(|p| p.id() == id)
    }

    pub fn route(self) -> Route {
        Route::Other(format!("settings:{}", self.id()))
    }

    /// The page behind a route made by [`Page::route`].
    pub fn from_route(r: &Route) -> Option<Page> {
        match r {
            Route::Other(s) => s.strip_prefix("settings:").and_then(Page::parse),
            _ => None,
        }
    }
}

/// Why the viewer is being sent to Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    NoNetwork,
    UpdateReady,
    MusicOutput,
    DiskFull,
    ServerOffline,
    PairPhone,
    RemoteNotWorking,
}

pub fn page_for(r: Reason) -> Page {
    match r {
        Reason::NoNetwork => Page::Network,
        Reason::UpdateReady => Page::Update,
        Reason::MusicOutput => Page::Sound,
        Reason::DiskFull => Page::Storage,
        Reason::ServerOffline => Page::Accounts,
        Reason::PairPhone => Page::Phones,
        Reason::RemoteNotWorking => Page::Remotes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn ids_are_unique_and_round_trip_through_parse_and_route() {
        let ids: HashSet<_> = Page::ALL.iter().map(|p| p.id()).collect();
        assert_eq!(ids.len(), Page::ALL.len());
        for p in Page::ALL {
            assert_eq!(Page::parse(p.id()), Some(p));
            assert_eq!(Page::from_route(&p.route()), Some(p));
            assert!(!p.label().is_empty());
        }
        assert_eq!(Page::parse("nope"), None);
        assert_eq!(Page::from_route(&Route::Home), None);
        assert_eq!(Page::from_route(&Route::Other("settings:zzz".into())), None);
        assert_eq!(Page::from_route(&Route::Other("video:network".into())), None);
    }

    #[test]
    fn every_page_sits_under_a_category_and_every_category_has_a_page() {
        for p in Page::ALL {
            assert!(CATEGORIES.contains(&p.category()), "{:?}", p);
        }
        for c in CATEGORIES {
            assert!(Page::ALL.iter().any(|p| p.category() == c), "{c} has no page");
        }
    }

    #[test]
    fn each_reason_leads_to_the_page_that_fixes_it() {
        assert_eq!(page_for(Reason::NoNetwork), Page::Network);
        assert_eq!(page_for(Reason::UpdateReady), Page::Update);
        assert_eq!(page_for(Reason::MusicOutput), Page::Sound);
        assert_eq!(page_for(Reason::DiskFull), Page::Storage);
        assert_eq!(page_for(Reason::ServerOffline), Page::Accounts);
        assert_eq!(page_for(Reason::PairPhone), Page::Phones);
        assert_eq!(page_for(Reason::RemoteNotWorking), Page::Remotes);
        assert_eq!(page_for(Reason::UpdateReady).category(), "System");
    }
}
