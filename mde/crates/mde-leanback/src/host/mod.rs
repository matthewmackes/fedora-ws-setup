//! Set-top host: Home, Settings, and appliance flows formerly in `mde-tv`.
//! Pure models stay headless (R5); the `mde-leanback` binary is the thin GTK window.

pub mod appfacts;
pub mod bing;
pub mod bluetooth;
pub mod btscreen;
pub mod btsession;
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
pub mod remap;
pub mod pin_store;
pub mod ports;
pub mod power;
pub mod preview;
pub mod safeflag;
pub mod safemode;
pub mod saver;
pub mod selfupdate;
pub mod serversel;
pub mod settings_info;
pub mod settings_view;
pub mod share;
pub mod soundfacts;
pub mod startup;
pub mod staticip;
pub mod storagefacts;
pub mod state;
pub mod tv;
pub mod usbexport;
pub mod yttakeout;
pub mod vpn;
pub mod wifi;
pub mod updateflow;
pub mod wizard;

pub use startup::StartupScreen;
pub use tv::Tv;
