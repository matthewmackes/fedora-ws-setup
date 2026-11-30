//! A reader for the Flightradar24 aircraft models: binary glTF **1.0** (`.glb`, version 1), the older format the standard `gltf`
//! crate does not read. A hologram needs only the triangles, so this reads positions, indices and the node transforms and
//! flattens the scene into one triangle soup (metres, Y up, nose along -Z or +Z as the model has it).
//!
//! File layout: a 20-byte header (`glTF`, version, total length, JSON length, content format), the JSON, then the binary buffer.
//! In the JSON everything is a map keyed by name: accessors, bufferViews, meshes, nodes, scenes.

use glam::{Mat4, Vec3};
use serde_json::Value;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Model {
    pub positions: Vec<[f32; 3]>,
    /// Triangle indices into `positions` (three per triangle).
    pub indices: Vec<u32>,
}

impl Model {
    /// The box around every vertex: (min, max); zero for an empty model.
    pub fn bounds(&self) -> (Vec3, Vec3) {
        let mut it = self.positions.iter().map(|p| Vec3::from(*p));
        let Some(first) = it.next() else { return (Vec3::ZERO, Vec3::ZERO) };
        it.fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p)))
    }

    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }
}

fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?))
}

/// Read a binary glTF 1.0 file into one triangle soup with every node's transform applied.
pub fn parse(bytes: &[u8]) -> Result<Model, String> {
    if bytes.get(0..4) != Some(b"glTF") {
        return Err("not a glTF binary file".into());
    }
    let version = u32_at(bytes, 4).ok_or("truncated header")?;
    if version != 1 {
        return Err(format!("glTF binary version {version}: only version 1 files are read here"));
    }
    let json_len = u32_at(bytes, 12).ok_or("truncated header")? as usize;
    let json_end = 20usize.checked_add(json_len).filter(|e| *e <= bytes.len()).ok_or("the JSON runs past the end of the file")?;
    let json: Value = serde_json::from_slice(&bytes[20..json_end]).map_err(|e| format!("bad JSON: {e}"))?;
    let bin = &bytes[json_end..];

    let accessor = |id: &str| -> Result<(&[u8], usize, usize, u64, String), String> {
        let a = json["accessors"].get(id).ok_or_else(|| format!("no accessor {id}"))?;
        let view = json["bufferViews"].get(a["bufferView"].as_str().unwrap_or("")).ok_or("no bufferView")?;
        let start = view["byteOffset"].as_u64().unwrap_or(0) as usize + a["byteOffset"].as_u64().unwrap_or(0) as usize;
        Ok((bin, start, a["count"].as_u64().unwrap_or(0) as usize, a["componentType"].as_u64().unwrap_or(0), a["type"].as_str().unwrap_or("").to_string()))
    };
    let stride_of = |id: &str| json["accessors"][id]["byteStride"].as_u64().unwrap_or(0) as usize;

    let read_positions = |id: &str| -> Result<Vec<[f32; 3]>, String> {
        let (bin, start, count, ctype, ty) = accessor(id)?;
        if ctype != 5126 || ty != "VEC3" {
            return Err(format!("accessor {id} is not float VEC3"));
        }
        let stride = if stride_of(id) == 0 { 12 } else { stride_of(id) };
        (0..count)
            .map(|i| {
                let o = start + i * stride;
                let f = |k: usize| bin.get(o + 4 * k..o + 4 * k + 4).map(|b| f32::from_le_bytes(b.try_into().unwrap()));
                Ok([f(0).ok_or("position data runs off the buffer")?, f(1).ok_or("position data runs off the buffer")?, f(2).ok_or("position data runs off the buffer")?])
            })
            .collect()
    };
    let read_indices = |id: &str| -> Result<Vec<u32>, String> {
        let (bin, start, count, ctype, _) = accessor(id)?;
        let size = match ctype {
            5123 => 2,
            5125 => 4,
            5121 => 1,
            c => return Err(format!("index accessor {id} has component type {c}")),
        };
        (0..count)
            .map(|i| {
                let o = start + i * size;
                let b = bin.get(o..o + size).ok_or("index data runs off the buffer")?;
                Ok(match size {
                    1 => b[0] as u32,
                    2 => u16::from_le_bytes([b[0], b[1]]) as u32,
                    _ => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                })
            })
            .collect()
    };

    let mut model = Model::default();
    // Walk the default scene's nodes depth-first, multiplying transforms down (column-major 4x4 `matrix` per node).
    let scene_id = json["scene"].as_str().unwrap_or("defaultScene");
    let roots: Vec<String> = json["scenes"][scene_id]["nodes"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
    let mut stack: Vec<(String, Mat4, usize)> = roots.into_iter().map(|n| (n, Mat4::IDENTITY, 0)).collect();
    while let Some((node_id, parent, depth)) = stack.pop() {
        if depth > 64 {
            return Err("the node tree is too deep".into());
        }
        let Some(node) = json["nodes"].get(&node_id) else { continue };
        let local = node["matrix"].as_array().filter(|m| m.len() == 16).map(|m| {
            let mut a = [0f32; 16];
            for (i, v) in m.iter().enumerate() {
                a[i] = v.as_f64().unwrap_or(0.0) as f32;
            }
            Mat4::from_cols_array(&a)
        });
        let world = parent * local.unwrap_or(Mat4::IDENTITY);
        for mesh_id in node["meshes"].as_array().into_iter().flatten().filter_map(|v| v.as_str()) {
            for prim in json["meshes"][mesh_id]["primitives"].as_array().into_iter().flatten() {
                if prim["mode"].as_u64().unwrap_or(4) != 4 {
                    continue; // only triangle lists
                }
                let (Some(pos_id), Some(idx_id)) = (prim["attributes"]["POSITION"].as_str(), prim["indices"].as_str()) else { continue };
                let base = model.positions.len() as u32;
                for p in read_positions(pos_id)? {
                    model.positions.push(world.transform_point3(Vec3::from(p)).to_array());
                }
                let n = (model.positions.len() as u32) - base;
                for i in read_indices(idx_id)? {
                    if i >= n {
                        return Err(format!("an index ({i}) points past its mesh's {n} vertices"));
                    }
                    model.indices.push(base + i);
                }
            }
        }
        for child in node["children"].as_array().into_iter().flatten().filter_map(|v| v.as_str()) {
            stack.push((child.to_string(), world, depth + 1));
        }
    }
    if model.indices.len() % 3 != 0 {
        model.indices.truncate(model.indices.len() / 3 * 3);
    }
    if model.indices.is_empty() {
        return Err("the file has no triangles".into());
    }
    Ok(model)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Build a small binary glTF 1.0 file: two single-triangle meshes, the second under a child node moved +10 on X.
    pub fn sample_glb() -> Vec<u8> {
        let mut bin: Vec<u8> = vec![];
        for p in [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
            for c in p {
                bin.extend_from_slice(&c.to_le_bytes());
            }
        }
        for i in [0u16, 1, 2] {
            bin.extend_from_slice(&i.to_le_bytes());
        }
        let json = serde_json::json!({
            "scene": "defaultScene", "scenes": {"defaultScene": {"nodes": ["root"]}},
            "nodes": {
                "root": {"children": ["child"], "matrix": [1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1], "meshes": ["m"]},
                "child": {"children": [], "matrix": [1,0,0,0, 0,1,0,0, 0,0,1,0, 10,0,0,1], "meshes": ["m"]}
            },
            "meshes": {"m": {"primitives": [{"attributes": {"POSITION": "pos"}, "indices": "idx", "mode": 4}]}},
            "accessors": {
                "pos": {"bufferView": "v", "byteOffset": 0, "byteStride": 0, "componentType": 5126, "count": 3, "type": "VEC3"},
                "idx": {"bufferView": "v", "byteOffset": 36, "componentType": 5123, "count": 3, "type": "SCALAR"}
            },
            "bufferViews": {"v": {"buffer": "binary_glTF", "byteLength": 42, "byteOffset": 0}}
        });
        let jb = serde_json::to_vec(&json).unwrap();
        let mut out = b"glTF".to_vec();
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&((20 + jb.len() + bin.len()) as u32).to_le_bytes());
        out.extend_from_slice(&(jb.len() as u32).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&jb);
        out.extend_from_slice(&bin);
        out
    }

    #[test]
    fn a_glb1_file_becomes_one_triangle_soup_with_node_transforms_applied() {
        let m = parse(&sample_glb()).unwrap();
        assert_eq!((m.positions.len(), m.triangle_count()), (6, 2));
        assert_eq!(m.positions[3], [10.0, 0.0, 0.0], "the child node moved its copy 10 along X");
        assert_eq!(m.indices, vec![0, 1, 2, 3, 4, 5]);
        let (lo, hi) = m.bounds();
        assert_eq!((lo, hi), (Vec3::new(0.0, 0.0, 0.0), Vec3::new(11.0, 1.0, 0.0)));
    }

    #[test]
    fn broken_files_say_what_is_wrong_and_never_panic() {
        assert!(parse(b"").unwrap_err().contains("not a glTF"));
        assert!(parse(b"GLB2").unwrap_err().contains("not a glTF"));
        let mut v2 = sample_glb();
        v2[4] = 2;
        assert!(parse(&v2).unwrap_err().contains("version 2"));
        let good = sample_glb();
        assert!(parse(&good[..30]).is_err(), "cut off in the JSON");
        let mut short = good.clone();
        short.truncate(good.len() - 20);
        assert!(parse(&short).unwrap_err().contains("runs off the buffer"), "binary data missing");
        // An index pointing past its mesh is refused.
        let mut bad = good.clone();
        let n = bad.len();
        bad[n - 2] = 9;
        assert!(parse(&bad).unwrap_err().contains("points past"));
    }

    /// The real downloaded models (set NV_MODEL_DIR to a folder holding b736.glb and a320.glb; run with --ignored).
    #[test]
    #[ignore]
    fn the_real_models_parse_with_sane_sizes() {
        let dir = std::env::var("NV_MODEL_DIR").expect("set NV_MODEL_DIR");
        for (name, min_tri, len_m) in [("b736", 5_000, (28.0, 45.0)), ("a320", 5_000, (28.0, 45.0))] {
            let m = parse(&std::fs::read(format!("{dir}/{name}.glb")).unwrap()).unwrap();
            let (lo, hi) = m.bounds();
            let size = hi - lo;
            let length = size.x.max(size.y).max(size.z);
            let top = m.positions.iter().fold([0.0f32; 3], |t, p| if p[1] > t[1] { *p } else { t });
            let wide = m.positions.iter().fold([0.0f32; 3], |t, p| if p[0].abs() > t[0].abs() { *p } else { t });
            eprintln!("{name}: {} vertices, {} triangles, size {size:?}, highest point z={:.1} (the tail fin), widest point z={:.1} (the wing tip), z range {:.1}..{:.1}", m.positions.len(), m.triangle_count(), top[2], wide[2], lo.z, hi.z);
            assert!(m.triangle_count() > min_tri, "{name}: {} triangles", m.triangle_count());
            assert!((len_m.0..len_m.1).contains(&length), "{name}: longest side {length} m");
        }
    }
}
