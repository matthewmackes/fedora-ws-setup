//! GLSL stage scenes (W1044, the GLSL part): a `.frag` file in the scenes folder is a scene. It is a Shadertoy-style fragment shader
//! (`void mainImage(out vec4 fragColor, in vec2 fragCoord)`) drawn over the whole picture by GTK's GL area, with these inputs:
//! `iResolution` (vec3, pixels), `iTime` (seconds), `iBeat` (1 on a beat, fading to 0), `iEnergy` (0-1), `iBands[32]` (spectrum, 0-1,
//! low to high), `iAccent`, `iSkyTop`, `iSkyBottom` (the weather and cover palette, vec3).
//! The wrapping and checking here are pure; compiling and drawing need the `gtk` feature.

pub const MAX_BYTES: usize = 32_000;
pub const BANDS: usize = 32;

const HEADER: &str = "#version 330 core\nuniform vec3 iResolution;\nuniform float iTime;\nuniform float iBeat;\nuniform float iEnergy;\nuniform float iBands[32];\nuniform vec3 iAccent;\nuniform vec3 iSkyTop;\nuniform vec3 iSkyBottom;\nout vec4 outColor;\n#line 1\n";
const FOOTER: &str = "\nvoid main() { vec4 c = vec4(0.0); mainImage(c, gl_FragCoord.xy); outColor = vec4(c.rgb, 1.0); }\n";

/// The complete fragment shader for a user's `mainImage` code, or the reason it is refused. The `#line 1` after the header makes
/// compiler messages point at the user's own line numbers.
pub fn wrap_fragment(user: &str) -> Result<String, String> {
    if user.trim().is_empty() {
        return Err("the shader is empty".into());
    }
    if user.len() > MAX_BYTES {
        return Err(format!("the shader is {} bytes; the limit is {MAX_BYTES}", user.len()));
    }
    for banned in ["#version", "#extension"] {
        if user.contains(banned) {
            return Err(format!("remove the `{banned}` line: the header is added for you (GLSL 330 core)"));
        }
    }
    if !user.contains("mainImage") {
        return Err("define `void mainImage(out vec4 fragColor, in vec2 fragCoord)`".into());
    }
    Ok(format!("{HEADER}{user}{FOOTER}"))
}

/// A scene's name from its file name: "slow_aurora-2.frag" gives "Slow aurora 2".
pub fn name_of(file_name: &str) -> String {
    let stem = file_name.rsplit('/').next().unwrap_or(file_name).trim_end_matches(".frag");
    let words: Vec<&str> = stem.split(['_', '-', ' ']).filter(|w| !w.is_empty()).collect();
    let joined = words.join(" ");
    let mut c = joined.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// Every `*.frag` file in a folder as (name, source), sorted by file name; unreadable or oversized files are listed as (file, reason).
pub fn load_dir(dir: &std::path::Path) -> (Vec<(String, String)>, Vec<(String, String)>) {
    let mut files: Vec<_> = std::fs::read_dir(dir).map(|d| d.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "frag")).collect()).unwrap_or_default();
    files.sort();
    let (mut ok, mut bad) = (vec![], vec![]);
    for p in files {
        let file = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        match std::fs::read_to_string(&p).map_err(|e| e.to_string()).and_then(|t| wrap_fragment(&t).map(|_| t)) {
            Ok(t) => ok.push((name_of(&file), t)),
            Err(e) => bad.push((file, e)),
        }
    }
    (ok, bad)
}

/// What a scene is given each frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Inputs {
    pub width: f32,
    pub height: f32,
    pub time: f32,
    pub beat: f32,
    pub energy: f32,
    pub bands: [f32; BANDS],
    pub accent: [f32; 3],
    pub sky_top: [f32; 3],
    pub sky_bottom: [f32; 3],
}

/// Spread any number of spectrum bands over the shader's 32, low to high (nearest band; silence for none).
pub fn resample_bands(bands: &[f32]) -> [f32; BANDS] {
    let mut out = [0.0f32; BANDS];
    if bands.is_empty() {
        return out;
    }
    for (i, o) in out.iter_mut().enumerate() {
        let src = (i * bands.len() / BANDS).min(bands.len() - 1);
        *o = bands[src].clamp(0.0, 1.0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "void mainImage(out vec4 fragColor, in vec2 fragCoord) { fragColor = vec4(iAccent * iEnergy, 1.0); }";

    #[test]
    fn a_good_shader_is_wrapped_with_the_header_and_a_main_and_user_lines_start_at_line_one() {
        let w = wrap_fragment(GOOD).unwrap();
        assert!(w.starts_with("#version 330 core\n"));
        assert!(w.contains("uniform float iBands[32];") && w.contains("mainImage(c, gl_FragCoord.xy)"));
        let (head, rest) = w.split_once("#line 1\n").unwrap();
        assert!(head.contains("iResolution") && rest.starts_with("void mainImage"), "the user's code follows the #line directive");
    }

    #[test]
    fn unsafe_or_unusable_shaders_are_refused_with_a_reason() {
        assert!(wrap_fragment("   ").unwrap_err().contains("empty"));
        assert!(wrap_fragment(&format!("#version 450\n{GOOD}")).unwrap_err().contains("#version"));
        assert!(wrap_fragment(&format!("#extension GL_X : enable\n{GOOD}")).unwrap_err().contains("#extension"));
        assert!(wrap_fragment("void main() {}").unwrap_err().contains("mainImage"));
        assert!(wrap_fragment(&"a".repeat(MAX_BYTES + 1)).unwrap_err().contains("limit"));
    }

    #[test]
    fn names_come_from_file_names_and_the_folder_loads_good_files_and_reports_bad_ones() {
        assert_eq!(name_of("slow_aurora-2.frag"), "Slow aurora 2");
        assert_eq!(name_of("/home/x/scenes/tunnel.frag"), "Tunnel");
        assert_eq!(name_of(".frag"), "");
        let dir = std::env::temp_dir().join(format!("shader-scenes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("b_glow.frag"), GOOD).unwrap();
        std::fs::write(dir.join("a_pulse.frag"), GOOD).unwrap();
        std::fs::write(dir.join("c_bad.frag"), "void main(){}").unwrap();
        std::fs::write(dir.join("notes.txt"), "ignored").unwrap();
        let (ok, bad) = load_dir(&dir);
        assert_eq!(ok.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["A pulse", "B glow"]);
        assert_eq!(bad.len(), 1);
        assert_eq!(bad[0].0, "c_bad.frag");
        assert!(load_dir(&dir.join("missing")).0.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_spectrum_is_spread_over_thirty_two_bands_whatever_its_size() {
        assert_eq!(resample_bands(&[]), [0.0; BANDS]);
        let r = resample_bands(&[0.25, 0.75]);
        assert!(r[..16].iter().all(|v| *v == 0.25) && r[16..].iter().all(|v| *v == 0.75));
        let big: Vec<f32> = (0..64).map(|i| i as f32 / 63.0).collect();
        let r = resample_bands(&big);
        assert!(r.windows(2).all(|w| w[0] <= w[1]), "still rising low to high");
        assert!(resample_bands(&[2.0, -1.0]).iter().all(|v| (0.0..=1.0).contains(v)), "clamped");
    }
}
