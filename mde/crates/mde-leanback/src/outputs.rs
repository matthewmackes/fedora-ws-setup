//! Audio output profiles and automatic switching (W1166). Each kind of output (HDMI to the TV, an AVR, a USB DAC,
//! Bluetooth, analog) remembers its own sample rate and volume cap, and when outputs come and go the box moves to
//! the best one without the viewer opening Settings. Pure: it works on PipeWire sink names and returns what to do.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Analog,
    Bluetooth,
    Hdmi,
    /// A USB audio device: the audiophile choice, preferred over everything.
    UsbDac,
}

/// Classify a PipeWire/ALSA sink name (`alsa_output.usb-...`, `bluez_output.XX...`, `...hdmi-stereo`).
pub fn classify(sink: &str) -> Kind {
    let s = sink.to_ascii_lowercase();
    if s.starts_with("bluez") || s.contains("bluez_") {
        Kind::Bluetooth
    } else if s.contains("usb") {
        Kind::UsbDac
    } else if s.contains("hdmi") || s.contains("displayport") {
        Kind::Hdmi
    } else {
        Kind::Analog
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    /// Output sample rate in Hz; 0 = automatic.
    pub rate: u32,
    /// Volume cap as a fraction; None = off.
    pub vol_cap: Option<f32>,
}

impl Default for Profile {
    fn default() -> Self {
        Profile { rate: 0, vol_cap: None }
    }
}

/// What to do after the set of outputs changed.
#[derive(Debug, Clone, PartialEq)]
pub struct Switch {
    /// The sink to make the default, or None to leave things alone.
    pub to: Option<String>,
    pub profile: Profile,
}

/// `current` is the default sink now, `available` every sink present after the change, `just_added` the sinks that
/// appeared. Rules: if the current output vanished, take the best remaining; if a new one is at least as good as the
/// current, switch to it (plugging in a DAC or connecting headphones is a request); never move to a worse one.
pub fn choose(current: Option<&str>, available: &[String], just_added: &[String], profile_for: &dyn Fn(Kind) -> Profile) -> Switch {
    let best_of = |list: &[String]| list.iter().max_by_key(|s| classify(s)).cloned();
    let pick = |sink: String| {
        let p = profile_for(classify(&sink));
        Switch { to: Some(sink), profile: p }
    };
    let none = Switch { to: None, profile: Profile::default() };
    let Some(cur) = current.filter(|c| available.iter().any(|a| a == c)) else {
        return best_of(available).map(pick).unwrap_or(none);
    };
    let cur_kind = classify(cur);
    match best_of(just_added).filter(|n| classify(n) >= cur_kind && n != cur) {
        Some(n) => pick(n),
        None => none,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }
    fn profiles(k: Kind) -> Profile {
        match k {
            Kind::UsbDac => Profile { rate: 96000, vol_cap: None },
            Kind::Bluetooth => Profile { rate: 0, vol_cap: Some(0.7) },
            _ => Profile::default(),
        }
    }

    #[test]
    fn sink_names_are_classified() {
        assert_eq!(classify("alsa_output.usb-Topping_D10-00.analog-stereo"), Kind::UsbDac);
        assert_eq!(classify("bluez_output.AA_BB_CC.1"), Kind::Bluetooth);
        assert_eq!(classify("alsa_output.pci-0000_00_1f.3.hdmi-stereo"), Kind::Hdmi);
        assert_eq!(classify("alsa_output.pci-0000_00_1f.3.analog-stereo"), Kind::Analog);
        assert!(Kind::UsbDac > Kind::Hdmi && Kind::Hdmi > Kind::Bluetooth && Kind::Bluetooth > Kind::Analog);
    }

    #[test]
    fn plugging_in_a_dac_switches_to_it_with_its_own_profile() {
        let hdmi = "alsa_output.pci.hdmi-stereo";
        let dac = "alsa_output.usb-DAC.analog-stereo";
        let s = choose(Some(hdmi), &v(&[hdmi, dac]), &v(&[dac]), &profiles);
        assert_eq!(s.to.as_deref(), Some(dac));
        assert_eq!(s.profile, Profile { rate: 96000, vol_cap: None });
    }

    #[test]
    fn a_new_output_that_is_worse_than_the_current_one_is_ignored() {
        let dac = "alsa_output.usb-DAC.analog-stereo";
        let analog = "alsa_output.pci.analog-stereo";
        assert_eq!(choose(Some(dac), &v(&[dac, analog]), &v(&[analog]), &profiles).to, None);
        assert_eq!(choose(Some(dac), &v(&[dac]), &[], &profiles).to, None, "nothing changed");
    }

    #[test]
    fn connecting_bluetooth_headphones_over_hdmi_is_not_a_downgrade_request_but_over_analog_it_is() {
        let hdmi = "alsa_output.pci.hdmi-stereo";
        let bt = "bluez_output.AA_BB.1";
        assert_eq!(choose(Some(hdmi), &v(&[hdmi, bt]), &v(&[bt]), &profiles).to, None, "HDMI outranks Bluetooth");
        let analog = "alsa_output.pci.analog-stereo";
        let s = choose(Some(analog), &v(&[analog, bt]), &v(&[bt]), &profiles);
        assert_eq!(s.to.as_deref(), Some(bt));
        assert_eq!(s.profile.vol_cap, Some(0.7), "Bluetooth keeps its own volume cap");
    }

    #[test]
    fn when_the_current_output_vanishes_the_best_remaining_takes_over() {
        let (hdmi, bt) = ("alsa_output.pci.hdmi-stereo", "bluez_output.AA_BB.1");
        let s = choose(Some("alsa_output.usb-DAC.analog-stereo"), &v(&[hdmi, bt]), &[], &profiles);
        assert_eq!(s.to.as_deref(), Some(hdmi));
        assert_eq!(choose(None, &v(&[bt]), &[], &profiles).to.as_deref(), Some(bt), "no default yet: pick one");
        assert_eq!(choose(Some("gone"), &[], &[], &profiles), Switch { to: None, profile: Profile::default() });
    }
}
