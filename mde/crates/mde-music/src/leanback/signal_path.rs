//! The signal path (W1028, rule R-L5 "honest signal path"): what happens to the sound between the file and the speakers,
//! built only from facts the player can report - the track's own format, the stream format GStreamer negotiated, whether
//! the EQ is doing anything, the software volume and the output device. Nothing here is guessed: a fact that is not
//! known is shown as unknown, and "bit-perfect" is only claimed for what we can prove (and never while the output is shared).

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PathInput {
    /// What the server says about the file: container/codec ("flac"), bit rate (kbps), sample rate (Hz).
    pub source_format: Option<String>,
    pub source_bitrate: Option<u32>,
    pub source_rate: Option<u32>,
    /// What GStreamer decoded to: sample rate (Hz), channels, sample format ("F32LE", "S24LE", ...).
    pub decoded: Option<Decoded>,
    /// The EQ is on and at least one band is not flat.
    pub eq_active: bool,
    /// Software volume, 1.0 = unity (no change).
    pub volume: f64,
    /// The output device or sink, when known.
    pub output: Option<String>,
    /// The server transcoded the stream (then it is not the original file).
    pub transcoded: bool,
    /// The crossfeed profile when one is on ("Light", ...), and the ReplayGain mode when on ("track", "album").
    pub crossfeed: Option<String>,
    pub replaygain: Option<String>,
    /// The playback buffer in seconds (0 = the engine's default) and how many times a stream has run dry this session.
    pub buffer_secs: u64,
    pub underruns: u64,
    /// The latest level reading while playing: (sample peak dBFS, true peak dBTP).
    pub level: Option<(f32, f32)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Decoded {
    pub rate: u32,
    pub channels: u32,
    pub format: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// Nothing is altered at this stage.
    Clean,
    /// This stage changes the signal (EQ on, volume below unity, transcoded...).
    Altered,
    /// We cannot tell.
    Unknown,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stage {
    pub name: &'static str,
    pub detail: String,
    pub level: Level,
}

fn lossless(format: &str) -> bool {
    matches!(format.to_ascii_lowercase().as_str(), "flac" | "alac" | "wav" | "wave" | "aiff" | "aif" | "ape" | "wv" | "wavpack" | "dsf" | "dff" | "pcm")
}

/// A DSD file (DSF or DFF). This player converts it to PCM; it does not pass DSD through (no DoP).
pub fn is_dsd(format: &str) -> bool {
    matches!(format.to_ascii_lowercase().as_str(), "dsf" | "dff" | "dsd")
}

fn khz(hz: u32) -> String {
    if hz % 1000 == 0 { format!("{} kHz", hz / 1000) } else { format!("{:.1} kHz", hz as f64 / 1000.0) }
}

/// Bits per sample from a GStreamer sample format name ("S24LE" -> 24, "F32LE" -> 32 float).
pub fn depth_of(format: &str) -> Option<(u32, bool)> {
    let f = format.to_ascii_uppercase();
    let float = f.starts_with('F');
    let digits: String = f.chars().filter(|c| c.is_ascii_digit()).collect();
    digits.parse().ok().map(|d| (d, float))
}

/// The stages, in the order the sound travels.
pub fn stages(i: &PathInput) -> Vec<Stage> {
    let mut out = Vec::new();
    // 1. Source: the file as stored.
    let mut src = Vec::new();
    if let Some(f) = &i.source_format {
        src.push(f.to_ascii_uppercase());
    }
    if let Some(r) = i.source_rate {
        src.push(khz(r));
    }
    if let Some(b) = i.source_bitrate {
        src.push(format!("{b} kbps"));
    }
    out.push(Stage { name: "Source", detail: if src.is_empty() { "format not reported".into() } else { src.join(" \u{b7} ") }, level: if i.transcoded { Level::Altered } else if src.is_empty() { Level::Unknown } else { Level::Clean } });
    if i.transcoded {
        out.push(Stage { name: "Server", detail: "transcoded (not the original file)".into(), level: Level::Altered });
    }
    if i.source_format.as_deref().is_some_and(is_dsd) {
        out.push(Stage { name: "DSD", detail: "converted to PCM (DSD is not passed through)".into(), level: Level::Altered });
    }
    // 2. Decoder: what came out.
    out.push(match &i.decoded {
        Some(d) => {
            let depth = depth_of(&d.format).map(|(b, f)| if f { format!("{b}-bit float") } else { format!("{b}-bit") }).unwrap_or_else(|| d.format.clone());
            let resampled = i.source_rate.is_some_and(|s| s != d.rate);
            Stage { name: "Decoder", detail: format!("{} \u{b7} {depth} \u{b7} {} ch{}", khz(d.rate), d.channels, if resampled { format!(" \u{b7} resampled from {}", khz(i.source_rate.unwrap_or(0))) } else { String::new() }), level: if resampled { Level::Altered } else { Level::Clean } }
        }
        None => Stage { name: "Decoder", detail: "nothing playing".into(), level: Level::Unknown },
    });
    // 3. DSP.
    out.push(Stage { name: "EQ", detail: if i.eq_active { "on".into() } else { "off (flat)".into() }, level: if i.eq_active { Level::Altered } else { Level::Clean } });
    if let Some(m) = &i.replaygain {
        out.push(Stage { name: "ReplayGain", detail: format!("{m} gain from the file's tags"), level: Level::Altered });
    }
    if let Some(p) = &i.crossfeed {
        out.push(Stage { name: "Crossfeed", detail: format!("{} (headphones)", p.to_lowercase()), level: Level::Altered });
    }
    // 4. Volume.
    let unity = (i.volume - 1.0).abs() < 1e-6;
    out.push(Stage { name: "Volume", detail: if unity { "software 100% (unity)".into() } else { format!("software {:.0}% ({:+.1} dB)", i.volume * 100.0, 20.0 * i.volume.max(1e-6).log10()) }, level: if unity { Level::Clean } else { Level::Altered } });
    if let Some((peak, tp)) = i.level {
        let fmt = |v: f32| if v <= -119.0 { "silence".to_string() } else { format!("{v:+.1}") };
        // A 12-segment LED bar of the peak over a 60 dB range (hi-fi style), then the numbers.
        let lit = (((peak + 60.0) / 60.0).clamp(0.0, 1.0) * 12.0).round() as usize;
        let bar: String = (0..12).map(|k| if k < lit { '\u{25AE}' } else { '\u{25AF}' }).collect();
        out.push(Stage { name: "Level", detail: format!("{bar} peak {} dBFS \u{b7} true peak {} dBTP{}", fmt(peak), fmt(tp), if tp >= 0.0 { " (may clip)" } else { "" }), level: if tp >= 0.0 { Level::Altered } else { Level::Clean } });
    }
    // Playback safety: the buffer and the underruns, always shown (an underrun is an audible glitch, never hidden).
    out.push(Stage { name: "Buffer", detail: format!("{} \u{b7} {} underrun{}", if i.buffer_secs == 0 { "default".to_string() } else { format!("{} s (large)", i.buffer_secs) }, i.underruns, if i.underruns == 1 { "" } else { "s" }), level: if i.underruns > 0 { Level::Altered } else { Level::Clean } });
    // 5. Output.
    out.push(Stage { name: "Output", detail: i.output.clone().unwrap_or_else(|| "system default (shared)".into()), level: Level::Unknown });
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Nothing the app does alters the samples. The output is shared with the system, so bit-perfect delivery is not promised.
    Untouched,
    /// The app alters the signal; the reasons, in plain words.
    Processed(Vec<String>),
    /// Not enough is known (nothing is playing).
    Unknown,
}

pub fn verdict(i: &PathInput) -> Verdict {
    if i.decoded.is_none() {
        return Verdict::Unknown;
    }
    let mut why = Vec::new();
    if i.transcoded {
        why.push("the server transcoded the stream".to_string());
    }
    if i.source_format.as_deref().is_some_and(|f| !lossless(f)) {
        why.push("the source is lossy".to_string());
    }
    if let (Some(s), Some(d)) = (i.source_rate, &i.decoded) {
        if s != d.rate {
            why.push(format!("resampled from {} to {}", khz(s), khz(d.rate)));
        }
    }
    if i.source_format.as_deref().is_some_and(is_dsd) {
        why.push("DSD is converted to PCM".to_string());
    }
    if i.eq_active {
        why.push("the EQ is on".to_string());
    }
    if i.crossfeed.is_some() {
        why.push("crossfeed is on".to_string());
    }
    if i.replaygain.is_some() {
        why.push("ReplayGain is on".to_string());
    }
    if (i.volume - 1.0).abs() > 1e-6 {
        why.push("the software volume is not at unity".to_string());
    }
    if why.is_empty() { Verdict::Untouched } else { Verdict::Processed(why) }
}

/// One line for the badge: "UNTOUCHED" / "PROCESSED: the EQ is on" / "".
pub fn badge(i: &PathInput) -> String {
    match verdict(i) {
        Verdict::Untouched => "UNTOUCHED \u{b7} output is shared with the system".into(),
        Verdict::Processed(w) => format!("PROCESSED: {}", w.join(", ")),
        Verdict::Unknown => String::new(),
    }
}

/// The DSP state to return to when bit-perfect mode is turned off again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SavedDsp {
    pub eq_bypass: bool,
}

/// Turning bit-perfect mode on: the EQ goes to bypass (remembering whether it already was), and nothing else is touched
/// (the volume in particular is never raised for you: a level jump is not ours to make; the path says if it is not unity).
pub fn enable(eq_bypass_now: bool) -> (bool, SavedDsp) {
    (true, SavedDsp { eq_bypass: eq_bypass_now })
}

/// Turning it off: the EQ returns to what it was before.
pub fn disable(saved: Option<SavedDsp>) -> bool {
    saved.map(|s| s.eq_bypass).unwrap_or(false)
}

/// The mode's own line for the path panel.
pub fn mode_line(on: bool) -> &'static str {
    if on { "BIT-PERFECT MODE ON: EQ bypassed" } else { "" }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flac_44() -> PathInput {
        PathInput { source_format: Some("flac".into()), source_bitrate: Some(900), source_rate: Some(44100), decoded: Some(Decoded { rate: 44100, channels: 2, format: "S16LE".into() }), eq_active: false, volume: 1.0, output: Some("PipeWire".into()), transcoded: false, crossfeed: None, replaygain: None, buffer_secs: 0, underruns: 0, level: None }
    }

    #[test]
    fn a_lossless_file_with_no_eq_unity_volume_and_no_resampling_is_untouched_but_never_promised_bit_perfect() {
        let i = flac_44();
        assert_eq!(verdict(&i), Verdict::Untouched);
        let b = badge(&i);
        assert!(b.starts_with("UNTOUCHED") && b.contains("shared"), "{b}");
        let s = stages(&i);
        assert_eq!(s.iter().map(|x| x.name).collect::<Vec<_>>(), ["Source", "Decoder", "EQ", "Volume", "Buffer", "Output"]);
        assert_eq!(s[0].detail, "FLAC \u{b7} 44.1 kHz \u{b7} 900 kbps");
        assert_eq!(s[1].detail, "44.1 kHz \u{b7} 16-bit \u{b7} 2 ch");
        assert_eq!((s[2].level, s[3].level, s[5].level), (Level::Clean, Level::Clean, Level::Unknown), "the output is never called clean");
    }

    #[test]
    fn every_way_the_app_changes_the_sound_is_named() {
        let mut i = flac_44();
        i.eq_active = true;
        i.volume = 0.5;
        i.decoded.as_mut().unwrap().rate = 48000;
        match verdict(&i) {
            Verdict::Processed(w) => {
                assert!(w.iter().any(|x| x.contains("EQ")) && w.iter().any(|x| x.contains("volume")) && w.iter().any(|x| x.contains("resampled from 44.1 kHz to 48 kHz")), "{w:?}");
            }
            v => panic!("{v:?}"),
        }
        let s = stages(&i);
        assert!(s[1].detail.contains("resampled from 44.1 kHz") && s[1].level == Level::Altered);
        assert_eq!(s[3].detail, "software 50% (-6.0 dB)");
        let mut lossy = flac_44();
        lossy.source_format = Some("mp3".into());
        assert_eq!(verdict(&lossy), Verdict::Processed(vec!["the source is lossy".into()]));
        let mut tc = flac_44();
        tc.transcoded = true;
        assert!(matches!(verdict(&tc), Verdict::Processed(w) if w[0].contains("transcoded")));
        assert!(stages(&tc).iter().any(|x| x.name == "Server" && x.level == Level::Altered));
    }

    #[test]
    fn nothing_playing_is_unknown_not_clean_and_missing_facts_are_said_so() {
        let none = PathInput { volume: 1.0, ..Default::default() };
        assert_eq!(verdict(&none), Verdict::Unknown);
        assert_eq!(badge(&none), "");
        let s = stages(&none);
        assert_eq!((s[0].detail.as_str(), s[0].level, s[1].detail.as_str()), ("format not reported", Level::Unknown, "nothing playing"));
        assert_eq!(depth_of("S24LE"), Some((24, false)));
        assert_eq!(depth_of("F32LE"), Some((32, true)));
        assert_eq!(depth_of("weird"), None);
    }

    #[test]
    fn bit_perfect_mode_bypasses_the_eq_remembers_what_it_was_and_restores_it() {
        assert_eq!(enable(false), (true, SavedDsp { eq_bypass: false }));
        assert_eq!(enable(true), (true, SavedDsp { eq_bypass: true }), "an EQ that was already bypassed is remembered as such");
        assert!(!disable(Some(SavedDsp { eq_bypass: false })), "the EQ comes back on");
        assert!(disable(Some(SavedDsp { eq_bypass: true })), "and stays bypassed if it was");
        assert!(!disable(None), "no memory: the EQ is left on, never silently bypassed");
        assert_eq!(mode_line(true), "BIT-PERFECT MODE ON: EQ bypassed");
        assert_eq!(mode_line(false), "");
    }

    #[test]
    fn crossfeed_and_replaygain_show_as_stages_and_make_the_path_processed() {
        let mut i = flac_44();
        assert_eq!(verdict(&i), Verdict::Untouched);
        i.crossfeed = Some("Light".into());
        i.replaygain = Some("track".into());
        let names: Vec<&str> = stages(&i).iter().map(|s| s.name).collect();
        assert!(names.contains(&"Crossfeed") && names.contains(&"ReplayGain"), "{names:?}");
        match verdict(&i) {
            Verdict::Processed(w) => assert!(w.iter().any(|x| x.contains("crossfeed")) && w.iter().any(|x| x.contains("ReplayGain")), "{w:?}"),
            v => panic!("{v:?}"),
        }
    }

    #[test]
    fn a_dsd_source_is_shown_as_converted_to_pcm_and_never_as_untouched() {
        let mut i = flac_44();
        i.source_format = Some("dsf".into());
        i.source_rate = Some(2822400);
        i.decoded = Some(Decoded { rate: 352800, channels: 2, format: "F32LE".into() });
        let st = stages(&i);
        let dsd = st.iter().find(|s| s.name == "DSD").expect("a DSD stage");
        assert!(dsd.detail.contains("converted to PCM") && dsd.level == Level::Altered);
        match verdict(&i) {
            Verdict::Processed(w) => assert!(w.iter().any(|x| x.contains("DSD is converted to PCM")), "{w:?}"),
            v => panic!("{v:?}"),
        }
        assert!(is_dsd("DFF") && is_dsd("dsf") && !is_dsd("flac"));
        assert!(stages(&flac_44()).iter().all(|s| s.name != "DSD"));
    }

    #[test]
    fn the_buffer_and_underruns_are_always_listed_and_an_underrun_marks_the_stage() {
        let mut i = flac_44();
        let find = |i: &PathInput| stages(i).into_iter().find(|s| s.name == "Buffer").unwrap();
        let s = find(&i);
        assert_eq!((s.detail.as_str(), s.level), ("default \u{b7} 0 underruns", Level::Clean));
        i.buffer_secs = 10;
        i.underruns = 1;
        let s = find(&i);
        assert_eq!(s.detail, "10 s (large) \u{b7} 1 underrun");
        assert_eq!(s.level, Level::Altered);
        i.underruns = 3;
        assert!(find(&i).detail.ends_with("3 underruns"));
    }

    #[test]
    fn the_level_line_shows_peak_and_true_peak_and_warns_when_the_true_peak_reaches_zero() {
        let mut i = flac_44();
        assert!(stages(&i).iter().all(|s| s.name != "Level"), "no reading, no line");
        i.level = Some((-6.0, -5.9));
        let s = stages(&i).into_iter().find(|s| s.name == "Level").unwrap();
        assert_eq!((s.detail.as_str(), s.level), ("\u{25AE}\u{25AE}\u{25AE}\u{25AE}\u{25AE}\u{25AE}\u{25AE}\u{25AE}\u{25AE}\u{25AE}\u{25AE}\u{25AF} peak -6.0 dBFS \u{b7} true peak -5.9 dBTP", Level::Clean));
        i.level = Some((-3.0, 0.4));
        let s = stages(&i).into_iter().find(|s| s.name == "Level").unwrap();
        assert!(s.detail.ends_with("+0.4 dBTP (may clip)") && s.level == Level::Altered, "{}", s.detail);
        i.level = Some((-120.0, -120.0));
        assert!(stages(&i).into_iter().find(|s| s.name == "Level").unwrap().detail.contains("peak silence dBFS"));
    }
}
