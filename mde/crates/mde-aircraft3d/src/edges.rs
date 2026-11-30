//! The lines a hologram is drawn with: not every triangle edge (a model has tens of thousands, which looks like noise) but the
//! feature edges: the outline, and the creases where two faces meet at a sharp angle. Vertices that sit at the same place are
//! welded first, because these models split vertices along every material seam.

use crate::gltf1::Model;
use glam::Vec3;
use std::collections::HashMap;

/// Edges (pairs of indices into `model.positions`) worth drawing: boundary edges (one face) and edges whose two faces differ in
/// direction by more than `crease_deg`. Each edge once.
pub fn feature_edges(model: &Model, crease_deg: f32) -> Vec<[u32; 2]> {
    // Weld: the same position (to a tenth of a millimetre) is one vertex.
    let mut weld: HashMap<[i64; 3], u32> = HashMap::new();
    let mut welded: Vec<u32> = Vec::with_capacity(model.positions.len());
    for p in &model.positions {
        let key = [(p[0] * 10_000.0).round() as i64, (p[1] * 10_000.0).round() as i64, (p[2] * 10_000.0).round() as i64];
        let next = weld.len() as u32;
        welded.push(*weld.entry(key).or_insert(next));
    }
    let cos_limit = crease_deg.to_radians().cos();
    // edge (welded a < welded b) -> (first original pair, normals of the faces that use it)
    let mut edges: HashMap<(u32, u32), ([u32; 2], Vec<Vec3>)> = HashMap::new();
    for tri in model.indices.chunks_exact(3) {
        let (a, b, c) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        let (pa, pb, pc) = (Vec3::from(model.positions[a]), Vec3::from(model.positions[b]), Vec3::from(model.positions[c]));
        let n = (pb - pa).cross(pc - pa);
        if n.length_squared() < 1e-12 {
            continue; // a sliver with no area
        }
        let n = n.normalize();
        for (i, j) in [(a, b), (b, c), (c, a)] {
            let (wi, wj) = (welded[i], welded[j]);
            if wi == wj {
                continue;
            }
            let key = (wi.min(wj), wi.max(wj));
            edges.entry(key).or_insert_with(|| ([i as u32, j as u32], vec![])).1.push(n);
        }
    }
    let mut out: Vec<[u32; 2]> = edges
        .into_values()
        .filter(|(_, ns)| ns.len() == 1 || ns.len() > 2 || (ns.len() == 2 && ns[0].dot(ns[1]) < cos_limit))
        .map(|(e, _)| e)
        .collect();
    out.sort_unstable();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A unit cube from 8 corners with each face split into two triangles (12 triangles).
    fn cube() -> Model {
        let p = |x: f32, y: f32, z: f32| [x, y, z];
        let positions = vec![p(0., 0., 0.), p(1., 0., 0.), p(1., 1., 0.), p(0., 1., 0.), p(0., 0., 1.), p(1., 0., 1.), p(1., 1., 1.), p(0., 1., 1.)];
        let quads = [[0, 3, 2, 1], [4, 5, 6, 7], [0, 1, 5, 4], [3, 7, 6, 2], [0, 4, 7, 3], [1, 2, 6, 5]];
        let indices = quads.iter().flat_map(|q| [q[0], q[1], q[2], q[0], q[2], q[3]]).collect();
        Model { positions, indices }
    }

    #[test]
    fn a_cube_has_twelve_feature_edges_and_its_face_diagonals_are_left_out() {
        let e = feature_edges(&cube(), 30.0);
        assert_eq!(e.len(), 12, "{e:?}");
    }

    #[test]
    fn welding_joins_split_vertices_and_a_single_triangle_is_all_boundary() {
        // The cube again with every triangle's vertices duplicated (as the real models do along seams): same result.
        let c = cube();
        let positions: Vec<[f32; 3]> = c.indices.iter().map(|i| c.positions[*i as usize]).collect();
        let split = Model { indices: (0..positions.len() as u32).collect(), positions };
        assert_eq!(feature_edges(&split, 30.0).len(), 12);
        let tri = Model { positions: vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]], indices: vec![0, 1, 2] };
        assert_eq!(feature_edges(&tri, 30.0).len(), 3);
        assert!(feature_edges(&Model::default(), 30.0).is_empty());
        // A flat sheet of two triangles has its four outer edges but not the shared diagonal.
        let sheet = Model { positions: vec![[0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.]], indices: vec![0, 1, 2, 0, 2, 3] };
        assert_eq!(feature_edges(&sheet, 30.0).len(), 4);
    }

    #[test]
    fn a_gentle_curve_is_not_creased_but_a_sharp_fold_is() {
        // Two triangles sharing an edge, folded by 10 degrees and then 90 degrees.
        let fold = |deg: f32| {
            let (s, c) = deg.to_radians().sin_cos();
            Model { positions: vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., -c, s]], indices: vec![0, 1, 2, 1, 0, 3] }
        };
        assert_eq!(feature_edges(&fold(10.0), 30.0).len(), 4, "a 10 degree bend: only the outline");
        assert_eq!(feature_edges(&fold(90.0), 30.0).len(), 5, "a sharp fold adds the crease");
    }
}
