//! W732: build the Jellyfin `DeviceProfile` from what this machine can actually decode,
//! so "Auto" direct-plays whenever possible and transcodes only when it must.

use serde_json::{json, Value};
use std::collections::BTreeSet;

/// What the local GStreamer install can decode/demux.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Capabilities {
    /// Jellyfin codec names: h264, hevc, vp9, av1, mpeg2video.
    pub video: BTreeSet<String>,
    /// Subset of `video` with a hardware decoder.
    pub video_hw: BTreeSet<String>,
    /// aac, ac3, eac3, dts, truehd, flac, opus, mp3, vorbis.
    pub audio: BTreeSet<String>,
    /// mkv, webm, mp4, m4v, mov, ts, avi.
    pub containers: BTreeSet<String>,
}

fn video_codec_of(factory: &str) -> Option<(&'static str, bool)> {
    // (codec, is_hardware)
    let f = factory;
    // Only decoders that register themselves when the hardware really supports the codec:
    // VA-API (`va*dec`, one factory per profile the driver exposes) and NVDEC (`nv*dec`).
    // `msdk*`, `qsv*` and `v4l2*` factories exist even with no usable hardware or runtime.
    let hw = (f.starts_with("va") && f.ends_with("dec") && !f.starts_with("vavp8")) || (f.starts_with("nv") && f.ends_with("dec"));
    let codec = if f.contains("h264") || f.contains("avc") {
        "h264"
    } else if f.contains("h265") || f.contains("hevc") {
        "hevc"
    } else if f.contains("vp9") {
        "vp9"
    } else if f.contains("av1") || f == "dav1d" {
        "av1"
    } else if f.contains("mpeg2") {
        "mpeg2video"
    } else {
        return None;
    };
    // Parsers / encoders are not decoders.
    if f.contains("parse") || f.contains("enc") {
        return None;
    }
    Some((codec, hw))
}

fn audio_codec_of(factory: &str) -> Option<&'static str> {
    Some(match factory {
        "faad" | "avdec_aac" | "avdec_aac_latm" | "fdkaacdec" => "aac",
        "a52dec" | "avdec_ac3" => "ac3",
        "avdec_eac3" => "eac3",
        "avdec_dca" | "dtsdec" => "dts",
        "avdec_truehd" => "truehd",
        "flacdec" | "avdec_flac" => "flac",
        "opusdec" | "avdec_opus" => "opus",
        "mpg123audiodec" | "avdec_mp3" | "mpg123" | "mpg123audiodec1" => "mp3",
        "vorbisdec" | "avdec_vorbis" => "vorbis",
        _ => return None,
    })
}

fn containers_of(factory: &str) -> &'static [&'static str] {
    match factory {
        "matroskademux" => &["mkv", "webm"],
        "qtdemux" => &["mp4", "m4v", "mov"],
        "tsdemux" => &["ts", "m2ts"],
        "avidemux" => &["avi"],
        _ => &[],
    }
}

impl Capabilities {
    /// Pure mapping from GStreamer element-factory names (decoders + demuxers).
    pub fn from_factories<S: AsRef<str>>(names: &[S]) -> Self {
        let mut c = Capabilities::default();
        for n in names {
            let n = n.as_ref();
            if let Some((codec, hw)) = video_codec_of(n) {
                c.video.insert(codec.into());
                if hw {
                    c.video_hw.insert(codec.into());
                }
            }
            if let Some(a) = audio_codec_of(n) {
                c.audio.insert(a.into());
            }
            for cont in containers_of(n) {
                c.containers.insert((*cont).into());
            }
        }
        c
    }

    /// Probe the live GStreamer registry.
    pub fn probe() -> Self {
        use gstreamer as gst;
        use gst::prelude::*;
        if gst::init().is_err() {
            return Self::default();
        }
        let mut names: Vec<String> = Vec::new();
        for ty in [gst::ElementFactoryType::DECODER, gst::ElementFactoryType::DEMUXER] {
            for f in gst::ElementFactory::factories_with_type(ty, gst::Rank::NONE) {
                names.push(f.name().to_string());
            }
        }
        Self::from_factories(&names)
    }
}

/// Which video codecs each container may carry for direct play.
fn container_video(container: &str) -> &'static [&'static str] {
    match container {
        "mkv" => &["h264", "hevc", "vp9", "av1", "mpeg2video"],
        "webm" => &["vp9", "av1"],
        "mp4" | "m4v" | "mov" => &["h264", "hevc", "av1", "vp9"],
        "ts" | "m2ts" => &["h264", "hevc", "mpeg2video"],
        "avi" => &["h264", "mpeg2video"],
        _ => &[],
    }
}

fn container_audio(container: &str) -> &'static [&'static str] {
    match container {
        "webm" => &["opus", "vorbis"],
        "avi" => &["mp3", "ac3", "aac"],
        _ => &["aac", "ac3", "eac3", "dts", "truehd", "flac", "opus", "mp3", "vorbis"],
    }
}

fn cond(property: &str, op: &str, value: &str) -> Value {
    json!({"Condition": op, "Property": property, "Value": value, "IsRequired": false})
}

/// Build the profile sent with `PlaybackInfo`.
/// `max_bitrate` is the user's cap in bits/s (0 = server default).
pub fn device_profile(caps: &Capabilities, max_bitrate: u64) -> Value {
    let mut direct = Vec::new();
    for container in &caps.containers {
        let vids: Vec<&str> = container_video(container).iter().copied().filter(|c| caps.video.contains(*c)).collect();
        let auds: Vec<&str> = container_audio(container).iter().copied().filter(|c| caps.audio.contains(*c)).collect();
        if vids.is_empty() || auds.is_empty() {
            continue;
        }
        direct.push(json!({
            "Container": container,
            "Type": "Video",
            "VideoCodec": vids.join(","),
            "AudioCodec": auds.join(","),
        }));
    }

    // Hardware decoders handle 4K; software is capped so Auto transcodes instead of stuttering.
    let mut codec_profiles = Vec::new();
    for codec in &caps.video {
        let (w, h) = if caps.video_hw.contains(codec) { (3840, 2160) } else { (1920, 1088) };
        codec_profiles.push(json!({
            "Type": "Video",
            "Codec": codec,
            // SDR only (epic decision Q10): the sink shows 8-bit SDR, so HDR / Dolby Vision sources
            // must be transcoded (the server tone-maps) instead of direct-played to a washed-out or
            // blank picture.
            "Conditions": [
                cond("Width", "LessThanEqual", &w.to_string()),
                cond("Height", "LessThanEqual", &h.to_string()),
                cond("VideoRangeType", "EqualsAny", "SDR"),
            ],
        }));
    }

    let mut p = json!({
        "Name": "Neighbourhood Video",
        "MaxStreamingBitrate": if max_bitrate > 0 { max_bitrate } else { 120_000_000 },
        "DirectPlayProfiles": direct,
        "CodecProfiles": codec_profiles,
        "TranscodingProfiles": [{
            "Container": "ts",
            "Type": "Video",
            "AudioCodec": "aac",
            "VideoCodec": "h264",
            "Context": "Streaming",
            "Protocol": "hls",
            "MaxAudioChannels": "6",
            "MinSegments": "1",
            "BreakOnNonKeyFrames": true,
        }],
        // Text subtitles are delivered as sidecars (we render them); image subtitles
        // are burnt in by the server unless the client renders them (W750).
        "SubtitleProfiles": [
            {"Format": "srt", "Method": "External"},
            {"Format": "subrip", "Method": "External"},
            {"Format": "ass", "Method": "External"},
            {"Format": "ssa", "Method": "External"},
            {"Format": "vtt", "Method": "External"},
            {"Format": "srt", "Method": "Embed"},
            {"Format": "ass", "Method": "Embed"},
            {"Format": "ssa", "Method": "Embed"},
            {"Format": "pgssub", "Method": "Embed"},
            {"Format": "dvdsub", "Method": "Embed"},
        ],
    });
    // A profile with no direct-play entries at all (empty registry) would make the
    // server always transcode, which is the safe outcome; keep the key present.
    if p["DirectPlayProfiles"].as_array().map(|a| a.is_empty()).unwrap_or(true) {
        p["DirectPlayProfiles"] = json!([]);
    }
    p
}

/// A profile for casting to a Chromecast-class TV, independent of what this machine can decode.
/// Conservative on purpose: H.264 (High, level 4.1, 8-bit), AAC/MP3, 1080p, SDR, MP4. Anything else is
/// transcoded by the server to HLS. Subtitles are burnt in because the Default Media Receiver gets only a
/// single video stream from us.
pub fn chromecast_profile(max_bitrate: u64) -> Value {
    json!({
        "Name": "Neighbourhood Video (Chromecast)",
        "MaxStreamingBitrate": if max_bitrate > 0 { max_bitrate } else { 20_000_000u64 },
        "DirectPlayProfiles": [
            {"Container": "mp4,m4v", "Type": "Video", "VideoCodec": "h264", "AudioCodec": "aac,mp3"},
        ],
        "CodecProfiles": [{
            "Type": "Video",
            "Codec": "h264",
            "Conditions": [
                cond("Width", "LessThanEqual", "1920"),
                cond("Height", "LessThanEqual", "1088"),
                cond("VideoBitDepth", "LessThanEqual", "8"),
                cond("VideoLevel", "LessThanEqual", "41"),
                cond("VideoRangeType", "EqualsAny", "SDR"),
            ],
        }],
        "TranscodingProfiles": [{
            "Container": "ts", "Type": "Video", "AudioCodec": "aac", "VideoCodec": "h264",
            "Context": "Streaming", "Protocol": "hls", "MaxAudioChannels": "2", "MinSegments": "1", "BreakOnNonKeyFrames": true,
        }],
        "SubtitleProfiles": [
            {"Format": "srt", "Method": "Encode"}, {"Format": "subrip", "Method": "Encode"}, {"Format": "ass", "Method": "Encode"},
            {"Format": "ssa", "Method": "Encode"}, {"Format": "vtt", "Method": "Encode"}, {"Format": "pgssub", "Method": "Encode"}, {"Format": "dvdsub", "Method": "Encode"},
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caps(names: &[&str]) -> Capabilities {
        Capabilities::from_factories(names)
    }

    #[test]
    fn maps_factories_to_codecs_and_flags_hardware_and_factories_that_exist_without_hardware_are_not_coun() {
        // Merged from `maps_factories_to_codecs_and_flags_hardware` and `factories_that_exist_without_hardware_are_not_counted_as_hardware`; each runs in its own closure.
        (|| {
        let c = caps(&["avdec_h264", "vah265dec", "vavp9dec", "dav1d", "avdec_mpeg2video", "faad", "avdec_ac3", "flacdec", "matroskademux", "qtdemux", "h264parse", "x264enc"]);
        assert!(c.video.contains("h264") && c.video.contains("hevc") && c.video.contains("vp9") && c.video.contains("av1") && c.video.contains("mpeg2video"));
        assert_eq!(c.video_hw.iter().cloned().collect::<Vec<_>>(), vec!["hevc", "vp9"], "only va* are hardware");
        assert!(c.audio.contains("aac") && c.audio.contains("ac3") && c.audio.contains("flac"));
        assert!(c.containers.contains("mkv") && c.containers.contains("mp4"));
        assert!(!c.video.contains("x264enc"), "encoders and parsers are not decoders");
    })();
        (|| {
        // These are all registered on a box whose GPU only decodes MPEG-2/VP9 (seen on this seat).
        let c = caps(&["msdkh264dec", "msdkh265dec", "msdkav1dec", "v4l2h264dec", "qsvh264dec", "avdec_h264", "libde265dec", "vampeg2dec", "vavp9dec"]);
        assert!(c.video.contains("h264") && c.video.contains("hevc"), "they still decode (in software)");
        assert_eq!(c.video_hw.iter().cloned().collect::<Vec<_>>(), vec!["mpeg2video", "vp9"], "only the va* ones are hardware");
        let p = device_profile(&c, 0);
        let h264 = p["CodecProfiles"].as_array().unwrap().iter().find(|e| e["Codec"] == "h264").unwrap();
        assert_eq!(h264["Conditions"][0]["Value"], "1920", "software h264 is capped so 4K transcodes instead of stuttering");
    })();
    }

    #[test]
    fn direct_play_only_lists_what_is_decodable_and_software_decode_is_capped_hardware_is_not() {
        // Merged from `direct_play_only_lists_what_is_decodable` and `software_decode_is_capped_hardware_is_not`; each runs in its own closure.
        (|| {
        let c = caps(&["avdec_h264", "faad", "matroskademux", "qtdemux"]);
        let p = device_profile(&c, 0);
        let dp = p["DirectPlayProfiles"].as_array().unwrap();
        let mkv = dp.iter().find(|e| e["Container"] == "mkv").expect("mkv");
        assert_eq!(mkv["VideoCodec"], "h264");
        assert_eq!(mkv["AudioCodec"], "aac");
        assert!(!dp.iter().any(|e| e["Container"] == "ts"), "no ts demuxer, no ts entry");
        // webm needs vp9/av1, which are missing, so it must not appear.
        assert!(dp.iter().all(|e| e["Container"] != "webm"));
    })();
        (|| {
        let c = caps(&["avdec_h264", "vah265dec", "faad", "matroskademux"]);
        let p = device_profile(&c, 0);
        let by = |codec: &str| p["CodecProfiles"].as_array().unwrap().iter().find(|e| e["Codec"] == codec).unwrap().clone();
        assert_eq!(by("h264")["Conditions"][0]["Value"], "1920");
        assert_eq!(by("hevc")["Conditions"][0]["Value"], "3840");
    })();
    }

    #[test]
    fn hdr_sources_are_never_direct_played_and_the_chromecast_profile_is_conservative_and_indepen() {
        // Merged from `hdr_sources_are_never_direct_played` and `the_chromecast_profile_is_conservative_and_independent_of_local_decoders`; each runs in its own closure.
        (|| {
        let c = caps(&["avdec_h264", "vah265dec", "vavp9dec", "dav1d", "faad", "matroskademux"]);
        let p = device_profile(&c, 0);
        for codec in ["h264", "hevc", "vp9", "av1"] {
            let prof = p["CodecProfiles"].as_array().unwrap().iter().find(|e| e["Codec"] == codec).unwrap();
            let range = prof["Conditions"].as_array().unwrap().iter().find(|x| x["Property"] == "VideoRangeType").unwrap_or_else(|| panic!("{codec}: no range condition"));
            assert_eq!((range["Condition"].as_str(), range["Value"].as_str()), (Some("EqualsAny"), Some("SDR")), "{codec}");
            assert_eq!(range["IsRequired"], false, "{codec}: only applies when the source reports a range");
        }
    })();
        (|| {
        let p = chromecast_profile(0);
        let dp = p["DirectPlayProfiles"].as_array().unwrap();
        assert_eq!(dp.len(), 1);
        assert_eq!((dp[0]["VideoCodec"].as_str(), dp[0]["Container"].as_str()), (Some("h264"), Some("mp4,m4v")), "no HEVC, no MKV");
        let conds = p["CodecProfiles"][0]["Conditions"].as_array().unwrap();
        for (prop, val) in [("Width", "1920"), ("VideoBitDepth", "8"), ("VideoLevel", "41"), ("VideoRangeType", "SDR")] {
            assert!(conds.iter().any(|c| c["Property"] == prop && c["Value"] == val), "missing {prop}={val}");
        }
        assert_eq!(p["TranscodingProfiles"][0]["Protocol"], "hls");
        assert!(p["SubtitleProfiles"].as_array().unwrap().iter().all(|s| s["Method"] == "Encode"), "subtitles are burnt in");
        assert_eq!(p["MaxStreamingBitrate"], 20_000_000u64);
        assert_eq!(chromecast_profile(8_000_000)["MaxStreamingBitrate"], 8_000_000u64);
    })();
    }

    #[test]
    fn bitrate_cap_and_empty_registry_and_profile_snapshot_is_stable_json() {
        // Merged from `bitrate_cap_and_empty_registry` and `profile_snapshot_is_stable_json`; each runs in its own closure.
        (|| {
        assert_eq!(device_profile(&caps(&["avdec_h264", "faad", "matroskademux"]), 20_000_000)["MaxStreamingBitrate"], 20_000_000);
        let none = device_profile(&Capabilities::default(), 0);
        assert_eq!(none["DirectPlayProfiles"], json!([]), "nothing decodable, so always transcode");
        assert_eq!(none["TranscodingProfiles"][0]["Protocol"], "hls");
    })();
        (|| {
        // Deterministic ordering (BTreeSet) so a registry hash can cache it.
        let c = caps(&["avdec_h264", "avdec_ac3", "faad", "matroskademux", "qtdemux"]);
        assert_eq!(device_profile(&c, 0), device_profile(&c, 0));
    })();
    }

    #[test]
    fn live_probe_does_not_panic() {
        // Whatever this machine has, probing must not panic and h264 should be common.
        let c = Capabilities::probe();
        eprintln!("probed: video={:?} hw={:?} audio={:?} containers={:?}", c.video, c.video_hw, c.audio, c.containers);
    }
}
