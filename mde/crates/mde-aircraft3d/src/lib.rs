//! 3D aircraft models (W1080-W1085): see the crate description. `gltf1` reads the models, `edges` finds the lines a hologram is
//! drawn with, `pose` does the orientation maths; with the `gtk` feature `render` draws it in a GtkGLArea.

pub mod cache;
pub mod catalog;
pub mod edges;
pub mod gltf1;
pub mod guard;
pub mod logos;
pub mod pose;
pub mod shader;
pub mod specs;
pub mod tint;

pub use gltf1::Model;
pub use glam;

#[cfg(feature = "gtk")]
pub mod render;

#[cfg(all(feature = "gtk", feature = "net"))]
pub mod panel;

#[cfg(feature = "gtk")]
pub mod shader_panel;
