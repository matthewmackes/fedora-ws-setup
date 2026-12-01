//! The Visual Stage (epic W1040+): scenes that turn the music (spectrum, tempo, mood) and the weather into drawing
//! primitives. Everything here is headless and deterministic (the same `Frame` always gives the same picture), so it is
//! tested without a screen; the apps draw the primitives (GTK/cairo today, a GPU renderer later) and the scene chooser
//! decides what to show. Music leads and the weather tints (Q30).

pub mod beat;
pub mod chooser;
pub mod mood;
pub mod plugin;
pub mod scene;
pub mod weather;

pub use beat::BeatTracker;
pub use chooser::pick;
pub use plugin::PluginScene;
pub use scene::{MapKind, MapLabel, MapLine, Plane};
pub use mood::{Mood, Tempo};
pub use scene::{render, Frame, Prim, SceneId};
pub use weather::{Palette, Sky};
