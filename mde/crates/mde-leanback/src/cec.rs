//! HDMI-CEC policy (W1168, Q37): what the box says to the TV and receiver, and when. Passthrough of the TV remote
//! is already handled by the evdev reader; this is the other direction. Pure: it produces [`Cmd`]s and the
//! `cec-client` stdin line for each (`libcec`'s `cec-client -s -d 1` reads one command per line); the host runs
//! the process. Each behaviour is a setting (Settings > Display / Sound), all on by default.

use crate::action::Action;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cmd {
    PowerOnTv,
    StandbyTv,
    /// Tell the TV to switch its input to this box.
    ActiveSource,
    VolumeUp,
    VolumeDown,
    Mute,
}

impl Cmd {
    /// The line for `cec-client` (logical address 0 is the TV).
    pub fn stdin_line(self) -> &'static str {
        match self {
            Cmd::PowerOnTv => "on 0",
            Cmd::StandbyTv => "standby 0",
            Cmd::ActiveSource => "as",
            Cmd::VolumeUp => "volup",
            Cmd::VolumeDown => "voldown",
            Cmd::Mute => "mute",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Prefs {
    /// Turn the TV on when the box wakes, put it in standby when the box sleeps.
    pub tv_power: bool,
    /// Switch the TV's input to the box when it wakes or starts.
    pub active_source: bool,
    /// Send volume keys to the TV or receiver (CEC system audio) when one answers.
    pub system_volume: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs { tv_power: true, active_source: true, system_volume: true }
    }
}

/// The box woke up or started: wake the TV, then take its input (order matters: a TV in standby ignores `as`).
pub fn on_wake(p: &Prefs) -> Vec<Cmd> {
    let mut v = Vec::new();
    if p.tv_power {
        v.push(Cmd::PowerOnTv);
    }
    if p.active_source {
        v.push(Cmd::ActiveSource);
    }
    v
}

/// The box is going to sleep or off.
pub fn on_sleep(p: &Prefs) -> Vec<Cmd> {
    if p.tv_power {
        vec![Cmd::StandbyTv]
    } else {
        Vec::new()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VolumeRoute {
    /// Send this CEC command to the TV or receiver; do not change the box's own volume.
    Cec(Cmd),
    /// Change the system (PipeWire) volume as usual.
    System,
}

/// Where a volume key goes. With a receiver that answers CEC system audio and the setting on, the TV or receiver
/// owns the volume; otherwise the box does.
pub fn route_volume(p: &Prefs, audio_system_present: bool, a: Action) -> VolumeRoute {
    if !(p.system_volume && audio_system_present) {
        return VolumeRoute::System;
    }
    match a {
        Action::VolumeUp => VolumeRoute::Cec(Cmd::VolumeUp),
        Action::VolumeDown => VolumeRoute::Cec(Cmd::VolumeDown),
        Action::Mute => VolumeRoute::Cec(Cmd::Mute),
        _ => VolumeRoute::System,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waking_turns_the_tv_on_before_taking_its_input() {
        assert_eq!(on_wake(&Prefs::default()), [Cmd::PowerOnTv, Cmd::ActiveSource]);
        assert_eq!(on_wake(&Prefs { tv_power: false, ..Prefs::default() }), [Cmd::ActiveSource]);
        assert_eq!(on_wake(&Prefs { tv_power: true, active_source: false, system_volume: true }), [Cmd::PowerOnTv]);
        assert!(on_wake(&Prefs { tv_power: false, active_source: false, system_volume: true }).is_empty());
    }

    #[test]
    fn sleeping_puts_the_tv_in_standby_only_when_allowed() {
        assert_eq!(on_sleep(&Prefs::default()), [Cmd::StandbyTv]);
        assert!(on_sleep(&Prefs { tv_power: false, ..Prefs::default() }).is_empty());
    }

    #[test]
    fn volume_keys_go_to_the_receiver_only_when_one_answers_and_the_setting_is_on() {
        let p = Prefs::default();
        assert_eq!(route_volume(&p, true, Action::VolumeUp), VolumeRoute::Cec(Cmd::VolumeUp));
        assert_eq!(route_volume(&p, true, Action::VolumeDown), VolumeRoute::Cec(Cmd::VolumeDown));
        assert_eq!(route_volume(&p, true, Action::Mute), VolumeRoute::Cec(Cmd::Mute));
        assert_eq!(route_volume(&p, false, Action::VolumeUp), VolumeRoute::System, "no receiver");
        assert_eq!(route_volume(&Prefs { system_volume: false, ..p }, true, Action::VolumeUp), VolumeRoute::System, "setting off");
        assert_eq!(route_volume(&p, true, Action::Ok), VolumeRoute::System, "only volume keys are routed");
    }

    #[test]
    fn the_cec_client_lines_are_the_ones_libcec_understands() {
        let lines: Vec<_> = [Cmd::PowerOnTv, Cmd::StandbyTv, Cmd::ActiveSource, Cmd::VolumeUp, Cmd::VolumeDown, Cmd::Mute].into_iter().map(Cmd::stdin_line).collect();
        assert_eq!(lines, ["on 0", "standby 0", "as", "volup", "voldown", "mute"]);
    }
}
