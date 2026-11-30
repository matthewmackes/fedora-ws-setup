//! Orientation and camera maths. The models are in metres with Y up and the nose along -Z (the tail fin is at +Z in both the
//! 737 and A320 files). Compass heading 0 is north, 90 east; the picture is drawn with north up the screen.

use crate::gltf1::Model;
use glam::{Mat4, Vec3};

/// The model's placement: yaw from the compass heading (clockwise seen from above), pitch up for a climb, bank with the right wing down.
pub fn orientation(heading_deg: f32, climb_deg: f32, bank_deg: f32) -> Mat4 {
    Mat4::from_rotation_y(-heading_deg.to_radians()) * Mat4::from_rotation_x(climb_deg.to_radians()) * Mat4::from_rotation_z(-bank_deg.to_radians())
}

/// The climb angle in degrees from a vertical rate (ft/min) and a ground speed (knots); 0 when either is unknown or the speed is
/// too low to mean anything. Capped at +-25: airliners do not pitch further, and an odd reading must not tumble the model.
pub fn climb_angle(vertical_fpm: Option<f64>, ground_kt: Option<f64>) -> f32 {
    let (Some(v), Some(g)) = (vertical_fpm, ground_kt) else { return 0.0 };
    if g < 40.0 {
        return 0.0;
    }
    // knots to feet per minute: 1 kt = 101.269 ft/min
    ((v / (g * 101.269)).atan().to_degrees() as f32).clamp(-25.0, 25.0)
}

/// The centre and the radius of a sphere around the model, to centre it at the origin and scale it to fill a view.
pub fn fit(model: &Model) -> (Vec3, f32) {
    let (lo, hi) = model.bounds();
    let centre = (lo + hi) * 0.5;
    let radius = model.positions.iter().map(|p| (Vec3::from(*p) - centre).length()).fold(0.0f32, f32::max);
    (centre, radius.max(0.001))
}

/// A camera a little above the model looking at the origin, far enough that a sphere of `radius` fills most of the view, and a
/// perspective projection for a view `aspect` (width over height) wide.
pub fn camera(aspect: f32, radius: f32) -> Mat4 {
    let fov = 35f32.to_radians();
    let dist = radius / (fov * 0.5).sin() * 1.12;
    let eye = Vec3::new(0.0, dist * 0.34, dist * 0.94);
    let view = Mat4::look_at_rh(eye, Vec3::ZERO, Vec3::Y);
    Mat4::perspective_rh_gl(fov, aspect.max(0.1), dist * 0.1, dist * 3.0) * view
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nose(m: Mat4) -> Vec3 {
        m.transform_vector3(Vec3::NEG_Z)
    }

    #[test]
    fn the_nose_points_along_the_compass_heading_and_up_in_a_climb() {
        let close = |a: Vec3, b: Vec3| (a - b).length() < 1e-5;
        // Screen: north is up the screen = -Z; east = +X.
        assert!(close(nose(orientation(0.0, 0.0, 0.0)), Vec3::NEG_Z));
        assert!(close(nose(orientation(90.0, 0.0, 0.0)), Vec3::X), "{:?}", nose(orientation(90.0, 0.0, 0.0)));
        assert!(close(nose(orientation(180.0, 0.0, 0.0)), Vec3::Z));
        assert!(close(nose(orientation(270.0, 0.0, 0.0)), Vec3::NEG_X));
        let climb = nose(orientation(0.0, 10.0, 0.0));
        assert!(climb.y > 0.17 && climb.y < 0.18, "{climb:?}");
        let dive = nose(orientation(90.0, -10.0, 0.0));
        assert!(dive.y < -0.17 && dive.x > 0.9);
        // A bank to the right drops the right wing (+X) below the left.
        let right_wing = orientation(0.0, 0.0, 20.0).transform_vector3(Vec3::X);
        assert!(right_wing.y < -0.3, "{right_wing:?}");
    }

    #[test]
    fn the_climb_angle_comes_from_the_vertical_rate_and_speed_and_never_goes_wild() {
        assert!((climb_angle(Some(2000.0), Some(250.0)) - 4.5).abs() < 0.1, "{}", climb_angle(Some(2000.0), Some(250.0)));
        assert!(climb_angle(Some(-1500.0), Some(180.0)) < -4.0);
        assert_eq!(climb_angle(None, Some(250.0)), 0.0);
        assert_eq!(climb_angle(Some(2000.0), None), 0.0);
        assert_eq!(climb_angle(Some(2000.0), Some(10.0)), 0.0, "too slow to mean anything");
        assert_eq!(climb_angle(Some(90_000.0), Some(60.0)), 25.0, "capped");
    }

    #[test]
    fn the_fit_centres_the_model_and_the_camera_sees_all_of_it() {
        let m = Model { positions: vec![[10.0, 0.0, 0.0], [12.0, 2.0, 0.0], [10.0, 0.0, 4.0]], indices: vec![0, 1, 2] };
        let (c, r) = fit(&m);
        assert!((c - Vec3::new(11.0, 1.0, 2.0)).length() < 1e-6 && r > 2.0 && r < 3.0, "{c:?} {r}");
        let vp = camera(16.0 / 9.0, r);
        for p in &m.positions {
            let q = vp * (Vec3::from(*p) - c).extend(1.0);
            let (x, y, z) = (q.x / q.w, q.y / q.w, q.z / q.w);
            assert!(x.abs() < 1.0 && y.abs() < 1.0 && z.abs() < 1.0, "{p:?} -> {x} {y} {z}");
        }
        assert_eq!(fit(&Model::default()).1, 0.001);
    }
}
