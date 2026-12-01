//! Scene plug-ins (W1044): a scene described in a JSON file, loaded from a folder at run time (no rebuild). Each layer is a
//! shape whose size and brightness are a base plus how much the music moves it. This is the declarative form; GLSL scenes wait
//! for the GPU renderer.
//!
//! ```json
//! { "name": "Pulse", "layers": [
//!   { "shape": "circle", "x": 0.5, "y": 0.5, "size": { "base": 0.1, "energy": 0.3, "beat": 0.05 },
//!     "alpha": { "base": 0.2, "energy": 0.5 }, "color": "accent" } ] }
//! ```
//! Shapes: `circle`, `ring`, `bars` (the spectrum), `dots` (drifting specks). `color` is `"accent"` (the weather and cover
//! palette) or `[r, g, b]` in 0-1. A value is a number or `{ base, energy, beat, bass }`.

use crate::scene::{Frame, Prim};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum Value {
    Number(f64),
    Mix {
        #[serde(default)]
        base: f64,
        #[serde(default)]
        energy: f64,
        #[serde(default)]
        beat: f64,
        #[serde(default)]
        bass: f64,
    },
}

impl Value {
    fn at(&self, f: &Frame) -> f64 {
        match self {
            Value::Number(n) => *n,
            Value::Mix { base, energy, beat, bass } => {
                let low = if f.bands.is_empty() { 0.0 } else { f.bands.iter().take(4).sum::<f32>() as f64 / f.bands.iter().take(4).count() as f64 };
                base + energy * f.energy() as f64 + beat * f.beat as f64 + bass * low
            }
        }
    }
}

fn half() -> Value {
    Value::Number(0.5)
}
fn one() -> Value {
    Value::Number(1.0)
}
fn small() -> Value {
    Value::Number(0.1)
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum Colour {
    Named(String),
    Rgb([f32; 3]),
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Layer {
    pub shape: String,
    #[serde(default = "half")]
    pub x: Value,
    #[serde(default = "half")]
    pub y: Value,
    #[serde(default = "small")]
    pub size: Value,
    #[serde(default = "one")]
    pub alpha: Value,
    #[serde(default)]
    pub color: Option<Colour>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct PluginScene {
    pub name: String,
    pub layers: Vec<Layer>,
}

/// Parse one scene file; the error says what is wrong so it can be shown.
pub fn parse(json: &str) -> Result<PluginScene, String> {
    let s: PluginScene = serde_json::from_str(json).map_err(|e| e.to_string())?;
    if s.name.trim().is_empty() {
        return Err("the scene has no name".into());
    }
    if s.layers.is_empty() || s.layers.len() > 64 {
        return Err("a scene needs between 1 and 64 layers".into());
    }
    for l in &s.layers {
        if !["circle", "ring", "bars", "dots"].contains(&l.shape.as_str()) {
            return Err(format!("unknown shape `{}` (use circle, ring, bars or dots)", l.shape));
        }
    }
    Ok(s)
}

/// Every `*.json` scene in a folder, sorted by file name; files that do not parse are returned as (file, error) so the app can say so.
pub fn load_dir(dir: &std::path::Path) -> (Vec<PluginScene>, Vec<(String, String)>) {
    let mut files: Vec<_> = std::fs::read_dir(dir).map(|d| d.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect()).unwrap_or_default();
    files.sort();
    let (mut ok, mut bad) = (vec![], vec![]);
    for p in files {
        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        match std::fs::read_to_string(&p).map_err(|e| e.to_string()).and_then(|t| parse(&t)) {
            Ok(s) => ok.push(s),
            Err(e) => bad.push((name, e)),
        }
    }
    (ok, bad)
}

fn hash(seed: u64) -> f32 {
    let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32
}

impl PluginScene {
    /// The picture for a frame: the weather background, then each layer. Every number is clamped so a careless file cannot draw
    /// outside the picture or with impossible colours.
    pub fn render(&self, f: &Frame) -> Vec<Prim> {
        let pal = f.palette();
        let mut out = vec![Prim::Fill { top: [pal.top[0], pal.top[1], pal.top[2], 1.0], bottom: [pal.bottom[0], pal.bottom[1], pal.bottom[2], 1.0] }];
        for l in &self.layers {
            let rgb = match &l.color {
                Some(Colour::Rgb(c)) => [c[0].clamp(0.0, 1.0), c[1].clamp(0.0, 1.0), c[2].clamp(0.0, 1.0)],
                _ => pal.accent,
            };
            let a = l.alpha.at(f).clamp(0.0, 1.0) as f32;
            let c = [rgb[0], rgb[1], rgb[2], a];
            let (x, y, size) = (l.x.at(f).clamp(0.0, 1.0) as f32, l.y.at(f).clamp(0.0, 1.0) as f32, l.size.at(f).clamp(0.0, 0.6) as f32);
            match l.shape.as_str() {
                "circle" => out.push(Prim::Circle { x, y, r: size, c }),
                "ring" => out.push(Prim::Ring { x, y, r: size, w: 0.006, c }),
                "bars" => {
                    let n = f.bands.len().max(1) as f32;
                    for (i, b) in f.bands.iter().enumerate() {
                        let h = (b.clamp(0.0, 1.0) * size * 4.0).min(0.9);
                        out.push(Prim::Rect { x: i as f32 / n + 0.1 / n, y: 0.95 - h, w: 0.8 / n, h, c });
                    }
                }
                _ => {
                    // dots: `size` is how many tens of specks (0.1 = 10), drifting upward with time
                    let count = ((size * 100.0).round() as u64).clamp(1, 200);
                    for i in 0..count {
                        let (hx, hy) = (hash(i * 2), hash(i * 2 + 1));
                        let yy = (hy as f64 - f.t * 0.05 * (0.5 + hx as f64)).rem_euclid(1.0) as f32;
                        out.push(Prim::Circle { x: hx, y: yy, r: 0.004 + 0.006 * f.beat, c });
                    }
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mood::{Mood, Tempo};
    use crate::weather::Sky;

    fn frame(energy: f32, beat: f32) -> Frame {
        Frame { bands: vec![energy; 8], t: 3.0, beat, mood: Mood::Warm, tempo: Tempo::Medium, sky: Sky::Clear, night: false, temp_f: None, art: None, high_contrast: false, trail: vec![], planes: vec![], map: Default::default(), labels: Default::default(), pins: Default::default(), aspect: 2.0 }
    }

    const PULSE: &str = r#"{"name":"Pulse","layers":[{"shape":"circle","x":0.5,"y":0.5,"size":{"base":0.1,"energy":0.3,"beat":0.05},"alpha":{"base":0.2,"energy":0.5},"color":"accent"},{"shape":"bars","size":0.1},{"shape":"dots","size":0.2,"color":[1,0.5,0]}]}"#;

    #[test]
    fn a_scene_file_parses_and_its_shapes_follow_the_music() {
        let s = parse(PULSE).unwrap();
        assert_eq!((s.name.as_str(), s.layers.len()), ("Pulse", 3));
        let radius = |f: &Frame| s.render(f).iter().find_map(|p| if let Prim::Circle { r, .. } = p { if *r > 0.05 { Some(*r) } else { None } } else { None }).unwrap();
        assert!(radius(&frame(0.9, 1.0)) > radius(&frame(0.0, 0.0)) + 0.2, "louder and on the beat is bigger");
        assert!(matches!(s.render(&frame(0.5, 0.0))[0], Prim::Fill { .. }), "the weather background comes first");
        assert_eq!(s.render(&frame(0.5, 0.2)), s.render(&frame(0.5, 0.2)), "repeatable");
    }

    #[test]
    fn mistakes_in_a_file_say_what_is_wrong_and_nothing_can_draw_outside_the_picture() {
        assert!(parse("not json").is_err());
        assert!(parse(r#"{"name":"","layers":[{"shape":"circle"}]}"#).unwrap_err().contains("no name"));
        assert!(parse(r#"{"name":"x","layers":[]}"#).unwrap_err().contains("between 1 and 64"));
        assert!(parse(r#"{"name":"x","layers":[{"shape":"star"}]}"#).unwrap_err().contains("unknown shape `star`"));
        let wild = parse(r#"{"name":"w","layers":[{"shape":"circle","x":9,"y":-4,"size":50,"alpha":7,"color":[3,-1,0.5]}]}"#).unwrap();
        for p in wild.render(&frame(1.0, 1.0)) {
            if let Prim::Circle { x, y, r, c } = p {
                assert!((0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y) && r <= 0.6 && c.iter().all(|v| (0.0..=1.0).contains(v)), "{x} {y} {r} {c:?}");
            }
        }
    }

    #[test]
    fn a_folder_loads_every_good_scene_in_name_order_and_reports_the_bad_ones() {
        let dir = std::env::temp_dir().join(format!("stage-plugins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("b.json"), PULSE).unwrap();
        std::fs::write(dir.join("a.json"), PULSE.replace("Pulse", "Alpha")).unwrap();
        std::fs::write(dir.join("c.json"), "{broken").unwrap();
        std::fs::write(dir.join("notes.txt"), "ignored").unwrap();
        let (ok, bad) = load_dir(&dir);
        assert_eq!(ok.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Alpha", "Pulse"]);
        assert_eq!(bad.len(), 1);
        assert_eq!(bad[0].0, "c.json");
        assert!(load_dir(&dir.join("missing")).0.is_empty(), "a missing folder is just empty");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
