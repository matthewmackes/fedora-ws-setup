//! MDE TV host (W1124a). The pure model lives here so it is tested without a display (R5); `main.rs`
//! is the thin GTK window. See `mde/crates/EPIC-MDE-TV.md`.
pub mod appfacts;
pub mod bing;
pub mod clearcache;
pub mod diag;
pub mod dnfupdate;
pub mod firstboot;
pub mod handoff;
pub mod layout;
pub mod look;
pub mod netfacts;
pub mod rowprefs;
pub mod home;
pub mod hwdecode;
pub mod pick;
pub mod pin_store;
pub mod power;
pub mod preview;
pub mod safeflag;
pub mod safemode;
pub mod saver;
pub mod selfupdate;
pub mod settings_view;
pub mod share;
pub mod soundfacts;
pub mod startup;
pub mod staticip;
pub mod storagefacts;
pub mod state;
pub mod tv;
pub mod usbexport;
pub mod wifi;
pub mod updateflow;
pub mod wizard;

pub use startup::StartupScreen;
pub use tv::Tv;
