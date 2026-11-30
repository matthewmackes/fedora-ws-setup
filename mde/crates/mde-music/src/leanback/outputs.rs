//! Output devices for Lean Back (W1020): the audio sinks PipeWire offers, which one is the system default, and switching
//! the default. This is the same thing the desktop's sound flyout does (`wpctl set-default`), with the default marked.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sink {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

/// Parse `wpctl status` into the audio sinks (only the Audio section's Sinks, not the Video section's).
pub fn parse_sinks(status: &str) -> Vec<Sink> {
    let mut out = Vec::new();
    let mut in_audio = false;
    let mut in_sinks = false;
    for raw in status.lines() {
        // Strip the tree-drawing characters but keep the text.
        let line: String = raw.chars().map(|c| if matches!(c, '\u{2502}' | '\u{251c}' | '\u{2514}' | '\u{2500}') { ' ' } else { c }).collect();
        let t = line.trim();
        if t == "Audio" {
            in_audio = true;
            in_sinks = false;
            continue;
        }
        if t == "Video" || t == "Settings" {
            in_audio = false;
            in_sinks = false;
            continue;
        }
        if !in_audio {
            continue;
        }
        if t.starts_with("Sinks:") {
            in_sinks = true;
            continue;
        }
        if t.ends_with(':') || t.starts_with("Sources:") || t.starts_with("Filters:") || t.starts_with("Streams:") || t.starts_with("Devices:") {
            in_sinks = false;
            continue;
        }
        if !in_sinks || t.is_empty() {
            continue;
        }
        let is_default = t.starts_with('*');
        let rest = t.trim_start_matches('*').trim();
        let Some(dot) = rest.find('.') else { continue };
        let id = rest[..dot].trim();
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        // The name ends before the "[vol: 0.55]" annotation.
        let after = rest[dot + 1..].trim();
        let name = after.split('[').next().unwrap_or(after).trim();
        if !name.is_empty() {
            out.push(Sink { id: id.to_string(), name: name.to_string(), is_default });
        }
    }
    out
}

pub fn list() -> Vec<Sink> {
    match std::process::Command::new("wpctl").arg("status").output() {
        Ok(o) => parse_sinks(&String::from_utf8_lossy(&o.stdout)),
        Err(_) => Vec::new(),
    }
}

/// Make `id` the system default sink. `Err` carries what to tell the user.
pub fn set_default(id: &str) -> Result<(), String> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
        return Err("not a device".into());
    }
    match std::process::Command::new("wpctl").args(["set-default", id]).status() {
        Ok(s) if s.success() => Ok(()),
        Ok(_) => Err("the system refused the change".into()),
        Err(_) => Err("wpctl (PipeWire) is not available".into()),
    }
}

/// The label for the menu: the name, marked when it is the default.
pub fn label(s: &Sink) -> String {
    if s.is_default { format!("{}  \u{2713} in use", s.name) } else { s.name.clone() }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATUS: &str = "PipeWire 'pipewire-0' [1.6.11, mm@host, cookie:1]\n \u{2514}\u{2500} Clients:\n        33. WirePlumber                         [1.6.11]\n\nAudio\n \u{251c}\u{2500} Devices:\n \u{2502}      49. Built-in Audio                      [alsa]\n \u{2502}  \n \u{251c}\u{2500} Sinks:\n \u{2502}  *   59. Built-in Audio Analog Stereo        [vol: 0.55]\n \u{2502}      72. USB DAC                             [vol: 1.00]\n \u{2502}      80. HDMI / DisplayPort 1                [vol: 1.00 MUTED]\n \u{2502}  \n \u{251c}\u{2500} Sources:\n \u{2502}  *   60. Built-in Audio Analog Stereo        [vol: 1.00]\n \u{2502}  \n \u{251c}\u{2500} Filters:\n \u{2502}  \n \u{2514}\u{2500} Streams:\n\nVideo\n \u{251c}\u{2500} Devices:\n \u{2502}      53. Integrated Camera                   [v4l2]\n \u{251c}\u{2500} Sinks:\n \u{2502}  *   99. Not an audio sink                   [vol: 1.00]\n";

    #[test]
    fn the_audio_sinks_are_listed_with_the_default_marked_and_nothing_from_other_sections() {
        let s = parse_sinks(STATUS);
        assert_eq!(s.iter().map(|x| (x.id.as_str(), x.name.as_str(), x.is_default)).collect::<Vec<_>>(), vec![("59", "Built-in Audio Analog Stereo", true), ("72", "USB DAC", false), ("80", "HDMI / DisplayPort 1", false)]);
        assert_eq!(label(&s[0]), "Built-in Audio Analog Stereo  \u{2713} in use");
        assert_eq!(label(&s[1]), "USB DAC");
        assert!(parse_sinks("").is_empty() && parse_sinks("nonsense\nAudio\n").is_empty());
    }

    #[test]
    fn only_a_numeric_device_id_can_be_set_as_the_default() {
        assert!(set_default("").is_err() && set_default("59; rm -rf /").is_err() && set_default("abc").is_err());
    }
}
