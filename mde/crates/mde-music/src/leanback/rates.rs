//! The output sample rate (W1022): PipeWire's graph runs at one rate and resamples everything to it. `clock.force-rate` pins
//! that rate (0 = automatic, follow the content within `clock.allowed-rates`). It is system-wide, so the menu says so, and the
//! result is read back so the screen shows what PipeWire actually did, not what was asked.

use std::process::Command;

/// The rates on offer, in menu order; 0 is Automatic.
pub const CHOICES: [u32; 5] = [0, 44100, 48000, 96000, 192000];

pub fn label(rate: u32) -> String {
    if rate == 0 {
        "Automatic".to_string()
    } else {
        format!("{} kHz", rate as f64 / 1000.0)
    }
}

/// The choice after `current` in the menu order, wrapping.
pub fn next(current: u32) -> u32 {
    let i = CHOICES.iter().position(|r| *r == current).unwrap_or(0);
    CHOICES[(i + 1) % CHOICES.len()]
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct State {
    /// The pinned rate, 0 when automatic.
    pub forced: u32,
    /// The graph's current clock rate.
    pub clock: u32,
    pub allowed: Vec<u32>,
}

/// Read `pw-metadata -n settings` output.
pub fn parse(out: &str) -> State {
    let mut s = State::default();
    for line in out.lines() {
        let value = |key: &str| -> Option<String> {
            let k = format!("key:'{key}' value:'");
            let i = line.find(&k)? + k.len();
            Some(line[i..].split('\'').next()?.to_string())
        };
        if let Some(v) = value("clock.force-rate") {
            s.forced = v.trim().parse().unwrap_or(0);
        }
        if let Some(v) = value("clock.rate") {
            s.clock = v.trim().parse().unwrap_or(0);
        }
        if let Some(v) = value("clock.allowed-rates") {
            s.allowed = v.split(|c: char| !c.is_ascii_digit()).filter_map(|t| t.parse().ok()).collect();
        }
    }
    s
}

pub fn read() -> Option<State> {
    let o = Command::new("pw-metadata").args(["-n", "settings"]).output().ok().filter(|o| o.status.success())?;
    Some(parse(&String::from_utf8_lossy(&o.stdout)))
}

/// Ask PipeWire to pin the rate (0 = automatic) and read back what it did.
pub fn set(rate: u32) -> Result<State, String> {
    let st = Command::new("pw-metadata").args(["-n", "settings", "0", "clock.force-rate", &rate.to_string()]).status().map_err(|e| format!("pw-metadata is not available: {e}"))?;
    if !st.success() {
        return Err("PipeWire refused the change".into());
    }
    std::thread::sleep(std::time::Duration::from_millis(300));
    read().ok_or_else(|| "could not read the rate back".into())
}

/// What to tell the viewer after asking for `want` and reading back `got`.
pub fn report(want: u32, got: &State) -> String {
    if want == 0 {
        format!("Output rate: automatic (the system is at {})", label(got.clock))
    } else if got.forced == want {
        format!("Output rate: {} for the whole system", label(want))
    } else {
        format!("Output rate: asked for {} but PipeWire reports {}", label(want), if got.forced == 0 { "automatic".to_string() } else { label(got.forced) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUT: &str = "Found \"settings\" metadata 32\nupdate: id:0 key:'clock.rate' value:'48000' type:''\nupdate: id:0 key:'clock.allowed-rates' value:'[ 44100 48000 96000 ]' type:''\nupdate: id:0 key:'clock.force-rate' value:'96000' type:''\n";

    #[test]
    fn pipewires_settings_are_read_and_unknown_or_empty_output_is_harmless() {
        assert_eq!(parse(OUT), State { forced: 96000, clock: 48000, allowed: vec![44100, 48000, 96000] });
        assert_eq!(parse(""), State::default());
        assert_eq!(parse("garbage key:'clock.force-rate' value:'abc'").forced, 0);
    }

    #[test]
    fn the_menu_cycles_through_automatic_and_the_fixed_rates_and_labels_are_plain() {
        let mut r = 0;
        let mut seen = vec![];
        for _ in 0..CHOICES.len() {
            r = next(r);
            seen.push(label(r));
        }
        assert_eq!(seen, ["44.1 kHz", "48 kHz", "96 kHz", "192 kHz", "Automatic"]);
        assert_eq!(next(12345), 44100, "an unknown value starts the cycle again");
    }

    #[test]
    fn the_report_says_what_pipewire_did_even_when_it_did_not_do_what_was_asked() {
        let got = State { forced: 96000, clock: 96000, allowed: vec![] };
        assert!(report(96000, &got).contains("96 kHz for the whole system"));
        assert!(report(192000, &got).contains("asked for 192 kHz but PipeWire reports 96 kHz"));
        assert!(report(0, &State { forced: 0, clock: 48000, allowed: vec![] }).contains("automatic (the system is at 48 kHz)"));
    }
}
