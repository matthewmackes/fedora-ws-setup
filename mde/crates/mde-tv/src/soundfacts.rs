//! What the Sound page shows (W1165): the default audio output, from PipeWire's `wpctl inspect @DEFAULT_AUDIO_SINK@`.
//! Parsing is pure and fixture-tested; [`read`] never fails (no PipeWire just means "Default output").

use std::process::{Command, Stdio};

/// The sink's human name: `node.description`, else `node.nick`, else `node.name`, from the `key = "value"` lines.
pub fn parse_inspect(text: &str) -> Option<String> {
    let find = |key: &str| {
        text.lines().find_map(|l| {
            let l = l.trim().trim_start_matches('*').trim();
            let (k, v) = l.split_once('=')?;
            (k.trim() == key).then(|| v.trim().trim_matches('"').to_string()).filter(|v| !v.is_empty())
        })
    };
    find("node.description").or_else(|| find("node.nick")).or_else(|| find("node.name"))
}

pub fn read() -> String {
    Command::new("wpctl")
        .args(["inspect", "@DEFAULT_AUDIO_SINK@"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| parse_inspect(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_else(|| "Default output".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    const REAL: &str = "id 52, type PipeWire:Interface:Node\n    audio.channels = \"2\"\n  * node.description = \"Built-in Audio Analog Stereo\"\n  * node.name = \"alsa_output.pci-0000_00_1f.3.analog-stereo\"\n  * node.nick = \"ALC257 Analog\"\n";

    #[test]
    fn the_description_wins_then_the_nick_then_the_name() {
        assert_eq!(parse_inspect(REAL).as_deref(), Some("Built-in Audio Analog Stereo"));
        assert_eq!(parse_inspect("node.nick = \"HDMI 1\"\nnode.name = \"x\"\n").as_deref(), Some("HDMI 1"));
        assert_eq!(parse_inspect("  * node.name = \"alsa_output.x\"").as_deref(), Some("alsa_output.x"));
    }

    #[test]
    fn nothing_useful_gives_none() {
        for junk in ["", "Could not find the object", "node.description = \"\"", "audio.channels = \"2\""] {
            assert_eq!(parse_inspect(junk), None, "{junk:?}");
        }
    }
}
