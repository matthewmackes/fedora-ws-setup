//! The aircraft model panel for WNY Now: the panel itself lives in `mde-aircraft3d` (shared with the Music Visual Stage); this
//! only turns a WNY Now aircraft record into the panel's neutral description.

pub use aircraft3d::panel::{Focus, ModelPanel};
use nv::cameras::aircraft::Aircraft;

pub fn focus_of(ac: &Aircraft) -> Focus {
    Focus {
        id: ac.hex.clone(),
        kind: ac.kind.clone(),
        callsign: ac.callsign.clone(),
        registration: ac.registration.clone(),
        description: ac.description.clone(),
        operator: ac.operator.clone(),
        track_deg: ac.track_deg,
        vertical_rate_fpm: ac.vertical_rate_fpm.map(|v| v as f64),
        ground_speed_kt: ac.ground_speed_kt,
        squawk: ac.squawk.clone(),
        emergency: ac.emergency,
    }
}
