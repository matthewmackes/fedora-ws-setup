//! Format branding, shared by Music, Video and the desktop windows: one look for FLAC, MP3, AAC, DVD, Blu-ray and the rest.
//!
//! These are our own colour-coded wordmark badges, not the formats' official logos. Most of those logos (MP3, DVD, Blu-ray,
//! Dolby, DTS) are licensed trademarks; a name set in a coloured badge says the same thing without borrowing artwork.
//! Pure: [`brand_for`] maps what a server or file reports to a [`Brand`]; the toolkit's CSS gives each `family` its colours.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    /// Lossless audio (FLAC, ALAC, WAV, AIFF, APE, WavPack, PCM).
    Lossless,
    /// High-resolution / direct-stream audio (DSD).
    HiRes,
    /// Lossy audio (MP3, AAC, Opus, Vorbis, WMA).
    Lossy,
    /// Surround and cinema sound (Dolby, DTS, Atmos).
    Surround,
    /// Video codecs (H.264, H.265, AV1, VP9, MPEG-2).
    Codec,
    /// Picture quality (4K, 1080p, HDR, Dolby Vision).
    Picture,
    /// Physical or disc sources (DVD, Blu-ray, UHD Blu-ray).
    Disc,
    /// Containers (MKV, MP4).
    Container,
    /// Where the copy lives: "On this box" (a stored copy in the media cache).
    Local,
}

impl Family {
    /// A symbolic icon from the desktop's open icon theme (Adwaita, freely licensed), looked up by name at run time: nothing is
    /// bundled. If the theme lacks it the badge is text only.
    pub fn icon_name(self) -> &'static str {
        match self {
            Family::Lossless | Family::HiRes | Family::Lossy => "audio-x-generic-symbolic",
            Family::Surround => "audio-speakers-symbolic",
            Family::Codec | Family::Picture | Family::Container => "video-x-generic-symbolic",
            Family::Disc => "media-optical-symbolic",
            Family::Local => "drive-harddisk-symbolic",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Family::Lossless => "lossless",
            Family::HiRes => "hires",
            Family::Lossy => "lossy",
            Family::Surround => "surround",
            Family::Codec => "codec",
            Family::Picture => "picture",
            Family::Disc => "disc",
            Family::Container => "container",
            Family::Local => "local",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Brand {
    /// The text on the badge.
    pub label: &'static str,
    pub family: Family,
}

impl Brand {
    /// The style classes for a GTK label: the shared badge look plus the family's colours.
    pub fn css_classes(&self) -> [&'static str; 3] {
        ["lb-badge", "lb-fmt", self.css_family()]
    }

    fn css_family(&self) -> &'static str {
        match self.family {
            Family::Lossless => "lb-fmt-lossless",
            Family::HiRes => "lb-fmt-hires",
            Family::Lossy => "lb-fmt-lossy",
            Family::Surround => "lb-fmt-surround",
            Family::Codec => "lb-fmt-codec",
            Family::Picture => "lb-fmt-picture",
            Family::Disc => "lb-fmt-disc",
            Family::Container => "lb-fmt-container",
            Family::Local => "lb-fmt-local",
        }
    }
}

/// The badge for a title whose copy is stored on this box (W1139/W1187). It says where the copy is, not what format it is,
/// so it sits first and is drawn in the brand amber.
pub const ON_THIS_BOX: Brand = Brand { label: "On this box", family: Family::Local };

const fn b(label: &'static str, family: Family) -> Option<Brand> {
    Some(Brand { label, family })
}

/// The badge for what a server or file reports: a codec, container, MIME type ("audio/flac"), disc name or picture grade. Case
/// and punctuation do not matter. `None` for anything not recognised (no badge is better than a wrong one).
pub fn brand_for(name: &str) -> Option<Brand> {
    let n = name.trim().to_ascii_lowercase();
    let n = n.trim_start_matches("audio/").trim_start_matches("video/").trim_start_matches("x-");
    let squashed: String = n.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    use Family::*;
    match squashed.as_str() {
        // lossless audio
        "flac" => b("FLAC", Lossless),
        "alac" | "applelossless" => b("ALAC", Lossless),
        "wav" | "wave" | "pcm" | "pcms16le" | "pcms24le" | "pcms32le" => b("WAV", Lossless),
        "aiff" | "aif" => b("AIFF", Lossless),
        "ape" | "monkeysaudio" => b("APE", Lossless),
        "wv" | "wavpack" => b("WavPack", Lossless),
        // hi-res
        "dsf" | "dff" | "dsd" | "dsd64" | "dsd128" => b("DSD", HiRes),
        // lossy audio
        "mp3" | "mpeg" | "mpeg3" | "mpga" => b("MP3", Lossy),
        "aac" | "m4a" | "mp4a" | "mp4alatm" | "aaclc" | "m4b" => b("AAC", Lossy),
        "ogg" | "vorbis" | "oga" => b("Vorbis", Lossy),
        "opus" => b("Opus", Lossy),
        "wma" | "wmav2" | "wmapro" => b("WMA", Lossy),
        // surround
        "ac3" | "dolbydigital" => b("Dolby Digital", Surround),
        "eac3" | "ddp" | "dolbydigitalplus" => b("Dolby Digital+", Surround),
        "truehd" | "dolbytruehd" => b("Dolby TrueHD", Surround),
        "atmos" | "dolbyatmos" => b("Dolby Atmos", Surround),
        "dts" | "dca" => b("DTS", Surround),
        "dtshd" | "dtshdma" | "dtshdmasteraudio" => b("DTS-HD", Surround),
        "dtsx" => b("DTS:X", Surround),
        // video codecs
        "h264" | "avc" | "avc1" | "x264" => b("H.264", Codec),
        "h265" | "hevc" | "hvc1" | "x265" => b("H.265", Codec),
        "av1" => b("AV1", Codec),
        "vp9" => b("VP9", Codec),
        "mpeg2" | "mpeg2video" | "mpg2" => b("MPEG-2", Codec),
        "vc1" => b("VC-1", Codec),
        // picture
        "4k" | "2160p" | "uhd" => b("4K", Picture),
        "1080p" | "fullhd" | "fhd" => b("1080p", Picture),
        "720p" | "hd" => b("720p", Picture),
        "480p" | "576p" | "sd" => b("SD", Picture),
        "hdr" | "hdr10" => b("HDR10", Picture),
        "hdr10plus" | "hdr10+" => b("HDR10+", Picture),
        "dolbyvision" | "dovi" | "dv" => b("Dolby Vision", Picture),
        "hlg" => b("HLG", Picture),
        // discs
        "dvd" | "dvdvideo" | "videots" | "iso9660dvd" => b("DVD", Disc),
        "bluray" | "blueray" | "bd" | "bdmv" | "bdrom" | "bdrip" | "brrip" => b("Blu-ray", Disc),
        "uhdbluray" | "uhdbd" | "bluray4k" | "4kbluray" => b("UHD Blu-ray", Disc),
        "cd" | "cdda" | "redbook" => b("CD", Disc),
        "vinyl" | "lp" => b("Vinyl", Disc),
        // containers
        "mkv" | "matroska" => b("MKV", Container),
        "mp4" | "m4v" | "isom" => b("MP4", Container),
        "avi" => b("AVI", Container),
        "webm" => b("WebM", Container),
        "ts" | "mpegts" | "m2ts" => b("MPEG-TS", Container),
        _ => None,
    }
}

/// The badges for a title or a path that names its source: "Movie (2010) 1080p BluRay x264 DTS-HD.mkv" gives Blu-ray, 1080p,
/// H.264, DTS-HD, MKV. Words only; nothing is guessed from the shape of a name.
pub fn brands_in(text: &str) -> Vec<Brand> {
    fn push_unique(out: &mut Vec<Brand>, bd: Option<Brand>) {
        if let Some(bd) = bd {
            if !out.contains(&bd) {
                out.push(bd);
            }
        }
    }
    // Replace the plain entry with its richer form in place (Blu-ray -> UHD Blu-ray), or add it.
    fn upgrade(out: &mut Vec<Brand>, plain: &str, richer: Option<Brand>) {
        if let Some(r) = richer {
            match out.iter().position(|x| x.label == plain) {
                Some(i) => out[i] = r,
                None => push_unique(out, Some(r)),
            }
        }
    }
    let norm: String = text.to_ascii_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() || c == '+' { c } else { ' ' }).collect();
    let mut out: Vec<Brand> = Vec::new();
    for tok in norm.split_whitespace() {
        push_unique(&mut out, brand_for(tok));
    }
    if norm.contains("dts hd") {
        upgrade(&mut out, "DTS", brand_for("dtshd"));
    }
    if norm.contains("dolby vision") {
        push_unique(&mut out, brand_for("dolbyvision"));
    }
    if norm.contains("uhd blu") || norm.contains("uhd bd") || norm.contains("4k blu") {
        upgrade(&mut out, "Blu-ray", brand_for("uhdbluray"));
    }
    // Bare "hd", "dv" and "uhd" are too ambiguous in titles to claim a picture grade or Dolby Vision from.
    out.retain(|x| !(x.label == "720p" && !norm.contains("720p")) && !(x.label == "Dolby Vision" && !norm.contains("dolby vision") && !norm.contains("dovi")));
    out
}

/// The badge CSS for the shared theme: every family gets its own colour, all readable on the dark background.
pub fn css() -> &'static str {
    r#"
.lb-fmt { font-weight: 700; letter-spacing: 0.02em; border-radius: 4px; padding: 0 6px; }
.lb-fmt-lossless  { background: #c9a227; color: #1b1500; }
.lb-fmt-hires     { background: #e5c76b; color: #1b1500; box-shadow: 0 0 0 1px #fff3b0 inset; }
.lb-fmt-lossy     { background: #3a4452; color: #e8edf3; }
.lb-fmt-surround  { background: #5b3fa8; color: #ffffff; }
.lb-fmt-codec     { background: #0f6e6e; color: #ffffff; }
.lb-fmt-picture   { background: #1f6fd1; color: #ffffff; }
.lb-fmt-disc      { background: #1c3a8a; color: #ffffff; box-shadow: 0 0 0 1px #7da2ff inset; }
.lb-fmt-container { background: #2b2f36; color: #c8d0da; }
.lb-fmt-local     { background: #ff9a1f; color: #1a1000; }
/* A light plate behind a logo, so dark logos read on the dark theme. */
.lb-logo-plate { background: #eef1f5; border-radius: 6px; padding: 3px 8px; }
"#
}

/// The badge CSS for the desktop windows, which do not install the Lean Back theme: the badge shape and size on top of the colours.
pub fn desktop_css() -> String {
    format!(".lb-badge {{ font-size: 11px; min-height: 18px; margin: 0 2px; }}\n{}", css())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn label(s: &str) -> Option<&'static str> {
        brand_for(s).map(|b| b.label)
    }

    #[test]
    fn the_named_formats_get_their_badge_whatever_the_case_or_mime_type_and_unknown_names_get_none() {
        for (input, want) in [
            ("flac", "FLAC"), ("FLAC", "FLAC"), ("audio/flac", "FLAC"), ("audio/x-flac", "FLAC"), ("ALAC", "ALAC"), ("wav", "WAV"), ("audio/x-wav", "WAV"),
            ("mp3", "MP3"), ("audio/mpeg", "MP3"), ("aac", "AAC"), ("m4a", "AAC"), ("audio/mp4a-latm", "AAC"), ("ogg", "Vorbis"), ("opus", "Opus"), ("dsf", "DSD"),
            ("ac3", "Dolby Digital"), ("eac3", "Dolby Digital+"), ("TrueHD", "Dolby TrueHD"), ("dts", "DTS"), ("DTS-HD MA", "DTS-HD"),
            ("h264", "H.264"), ("HEVC", "H.265"), ("av1", "AV1"), ("4K", "4K"), ("1080p", "1080p"), ("HDR10", "HDR10"), ("dolby vision", "Dolby Vision"),
            ("DVD", "DVD"), ("bluray", "Blu-ray"), ("Blu-ray", "Blu-ray"), ("BDMV", "Blu-ray"), ("blueray", "Blu-ray"), ("UHD Blu-ray", "UHD Blu-ray"),
            ("mkv", "MKV"), ("video/x-matroska", "MKV"), ("mp4", "MP4"), ("video/mp4", "MP4"),
        ] {
            assert_eq!(label(input), Some(want), "{input}");
        }
        for unknown in ["", "  ", "weird", "audio/unknown", "mpeg-dash"] {
            assert_eq!(label(unknown), None, "{unknown:?}");
        }
    }

    #[test]
    fn families_separate_lossless_hires_lossy_surround_picture_and_discs_so_each_gets_its_own_colour() {
        let fam = |s| brand_for(s).unwrap().family;
        assert_eq!(fam("flac"), Family::Lossless);
        assert_eq!(fam("dsf"), Family::HiRes);
        assert_eq!(fam("mp3"), Family::Lossy);
        assert_eq!(fam("atmos"), Family::Surround);
        assert_eq!(fam("hevc"), Family::Codec);
        assert_eq!(fam("4k"), Family::Picture);
        assert_eq!(fam("bluray"), Family::Disc);
        assert_eq!(fam("mkv"), Family::Container);
        // Every family has a CSS rule, and the classes name the family.
        for f in [Family::Lossless, Family::HiRes, Family::Lossy, Family::Surround, Family::Codec, Family::Picture, Family::Disc, Family::Container] {
            let class = Brand { label: "x", family: f }.css_classes()[2];
            assert!(css().contains(&format!(".{class} ")), "{class} has a rule");
            assert!(class.ends_with(f.key()));
        }
    }

    #[test]
    fn a_release_name_gives_its_source_picture_codec_and_sound_without_guessing() {
        let l = |t: &str| brands_in(t).iter().map(|b| b.label).collect::<Vec<_>>();
        assert_eq!(l("Movie (2010) 1080p BluRay x264 DTS-HD.mkv"), ["1080p", "Blu-ray", "H.264", "DTS-HD", "MKV"]);
        assert_eq!(l("Movie.2160p.UHD.BluRay.HDR10.HEVC.TrueHD.Atmos.mkv"), ["4K", "UHD Blu-ray", "HDR10", "H.265", "Dolby TrueHD", "Dolby Atmos", "MKV"]);
        assert_eq!(l("Concert DVD (NTSC).iso"), ["DVD"]);
        assert!(l("Just A Plain Title").is_empty());
        assert!(!l("The HD Show").contains(&"720p"), "a bare word like HD is not a 720p claim");
        assert_eq!(l("Album [FLAC 24-96]"), ["FLAC"]);
    }

    #[test]
    fn every_family_has_an_open_theme_icon_name_and_discs_and_sound_have_their_own() {
        for f in [Family::Lossless, Family::HiRes, Family::Lossy, Family::Surround, Family::Codec, Family::Picture, Family::Disc, Family::Container] {
            assert!(f.icon_name().ends_with("-symbolic"), "{f:?}");
        }
        assert_eq!(Family::Disc.icon_name(), "media-optical-symbolic");
        assert_ne!(Family::Surround.icon_name(), Family::Lossless.icon_name());
        assert_eq!(Family::Lossless.icon_name(), Family::Lossy.icon_name(), "audio formats share the note");
    }

    #[test]
    fn dvd_and_bluray_discs_use_the_disc_look_and_hires_audio_is_marked_apart_from_ordinary_lossless() {
        assert_ne!(brand_for("flac").unwrap().css_classes()[2], brand_for("dsf").unwrap().css_classes()[2]);
        assert_eq!(brand_for("dvd").unwrap().family, brand_for("bluray").unwrap().family);
        assert!(css().contains("box-shadow"), "discs and hi-res carry a ring");
    }
}
