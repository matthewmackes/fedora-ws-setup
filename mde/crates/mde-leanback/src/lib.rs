//! Lean Back core (W830/W831): the contract shared by Neighbourhood Video and Music.
//!
//! Headless on purpose (rule R5): every screen is a pure-Rust model that turns an [`Action`] into
//! [`Effect`]s; a thin GTK view (added with W833/W834) only draws the model. That is what lets the
//! input-flow tests run in `cargo test` without a display.
//!
//! The contract, frozen by W831:
//! * [`action`]: the closed `Action` set and the key-code → `Action` maps (R1).
//! * [`input`]: duplicate-press filtering (R4) and long-press detection.
//! * [`focus`]: spatial D-pad navigation and reachability checks (R2).
//! * [`screen`]: the `Screen` trait, `Effect`, `Legend`, and the `Navigator` back-stack (Q13).
//! * [`osd`] / [`idle`]: on-screen display model, idle fade and "still watching".
//! * [`guide`]: `GuideSource` (Timeline and Shelf layouts) and channel stepping.
//! * [`seek`], [`digits`], [`volume`]: accelerated seek, channel-number entry, system volume.
//! * [`metrics`] / [`theme`]: 10-foot sizing from the output height and the shared dark CSS (W834/W835).
//! * [`testkit`]: the W845 harness that drives screens with `Action` scripts.

pub mod action;
pub mod series;
pub mod app;
/// Set-top appliance host (Home, Settings, power/network flows). Formerly `mde-tv`.
pub mod host;
pub mod arbiter;
pub mod brand;
pub mod cec;
pub mod chip;
pub mod cookies;
pub mod decode;
pub mod digits;
pub mod displaymode;
pub mod evdev;
pub mod hidremote;
pub mod focus;
pub mod guard;
pub mod guide;
pub mod guide_model;
pub mod identity;
pub mod hub;
pub mod homeshelves;
pub mod idle;
pub mod input;
pub mod kdeconnect;
pub mod keyboard;
pub mod keyover;
pub mod keymap_file;
pub mod launch;
pub mod leave;
pub mod meta;
pub mod mediadefaults;
pub mod metrics;
pub mod motion;
pub mod material;
pub mod mce;
pub mod notify;
pub mod offline;
pub mod osd;
pub mod outputs;
pub mod perf;
pub mod prebuffer;
pub mod preview;
pub mod rail;
pub mod prefs;
pub mod screen;
pub mod searchgroups;
pub mod screensaver;
pub mod segments;
pub mod radiocard;
pub mod marquee;
pub mod playbar;
pub mod status;
pub mod seek;
pub mod servers;
pub mod settings;
pub mod testkit;
pub mod trickplay;
pub mod tile;
pub mod theme;
pub mod volume;

#[cfg(feature = "gtk")]
pub mod idle_view;
#[cfg(feature = "gtk")]
pub mod keyboard_view;
#[cfg(feature = "gtk")]
pub mod osd_view;
#[cfg(feature = "gtk")]
pub mod view;
pub mod wake;
pub mod access;
pub mod detail;
pub mod keytest;
pub mod emptystate;
pub mod backdrop;

#[cfg(feature = "gtk")]
pub mod art_view;
pub mod sourceicon;
#[cfg(feature = "gtk")]
pub mod guide_view;

pub use action::Action;
pub use screen::{Effect, Legend, Navigator, Route, Screen};
