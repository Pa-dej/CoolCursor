use serde::{Deserialize, Serialize};
use serde_json_lenient::{self as json, Value};
use std::{fs, path::PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    MotionBlur,
    Trail,
    Phosphor,
    Monkey,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FullscreenPause {
    Off,
    Exclusive,
    Any,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Settings {
    pub enabled: bool,
    pub mode: Mode,
    pub duration_ms: i32,
    pub intensity: f64,
    pub monkey_strength: i32,
    pub spacing_px: i32,
    pub fps: i32,
    pub trail_width: i32,
    pub trail_color: String,
    pub smoothing: bool,
    pub latency_compensation_ms: f64,
    pub fullscreen_pause: FullscreenPause,
    pub disable_windows_trails: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            mode: Mode::Phosphor,
            duration_ms: 300,
            intensity: 0.4,
            monkey_strength: 50,
            spacing_px: 1,
            fps: 0,
            trail_width: 6,
            trail_color: "#E6F0FF".into(),
            smoothing: true,
            latency_compensation_ms: -1.0,
            fullscreen_pause: FullscreenPause::Any,
            disable_windows_trails: true,
        }
    }
}
impl Settings {
    pub fn path() -> PathBuf {
        PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default())
            .join("CoolCursor")
            .join("settings.json")
    }
    pub fn load() -> Self {
        fs::read_to_string(Self::path())
            .ok()
            .and_then(|text| Self::parse(&text))
            .unwrap_or_default()
    }
    fn parse(text: &str) -> Option<Self> {
        let input: Value = json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
        // Match keys against the serialized defaults, including newly added fields.
        let mut canonical = json::to_value(Self::default()).ok()?;
        let fields = canonical.as_object_mut()?;
        for (key, value) in input.as_object()? {
            if let Some((_, dest)) = fields
                .iter_mut()
                .find(|(name, _)| name.eq_ignore_ascii_case(key))
            {
                *dest = value.clone();
            }
        }
        for (name, variants) in [
            ("Mode", &["MotionBlur", "Trail", "Phosphor", "Monkey"][..]),
            ("FullscreenPause", &["Off", "Exclusive", "Any"][..]),
        ] {
            let value = fields.get_mut(name)?;
            let label = match value.as_str() {
                Some(s) => s.trim().to_owned(),
                None => value.as_i64()?.to_string(),
            };
            // Preserve the user's other preferences when loading the retired mode.
            if name == "Mode" && (label.eq_ignore_ascii_case("Software") || label == "4") {
                *value = Value::from("Phosphor");
                continue;
            }
            let index = variants
                .iter()
                .position(|v| v.eq_ignore_ascii_case(&label))
                .or_else(|| label.parse().ok())?;
            *value = Value::from(*variants.get(index)?);
        }
        let mut s: Self = json::from_value(canonical).ok()?;
        s.monkey_strength = s.monkey_strength.clamp(0, 300);
        s.duration_ms = s.duration_ms.clamp(10, 2000);
        s.intensity = s.intensity.clamp(0.0, 1.0);
        s.spacing_px = s.spacing_px.clamp(1, 32);
        if s.fps != 0 {
            s.fps = s.fps.clamp(30, 500);
        }
        s.trail_width = s.trail_width.clamp(1, 64);
        s.latency_compensation_ms = if s.latency_compensation_ms < 0.0 {
            -1.0
        } else {
            s.latency_compensation_ms.min(50.0)
        };
        Some(s)
    }
    pub fn save(&self) {
        let path = Self::path();
        if let (Some(dir), Ok(data)) = (path.parent(), json::to_vec_pretty(self))
            && fs::create_dir_all(dir).is_ok()
        {
            let _ = fs::write(path, data);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matches_original_settings() {
        #[derive(Deserialize)]
        struct Case {
            input: String,
            expected: Settings,
        }
        for line in include_str!("../tests/settings.jsonl").lines() {
            let case: Case = json::from_str(line).unwrap();
            assert_eq!(
                Settings::parse(&case.input).unwrap_or_default(),
                case.expected
            );
        }
    }
    #[test]
    fn retired_mode_keeps_other_preferences() {
        for input in [
            r#"{"Mode":"Software","Fps":240,"Enabled":false,"SoftwareBlur":75}"#,
            r#"{"Mode":4,"Fps":240,"Enabled":false}"#,
        ] {
            let s = Settings::parse(input).unwrap();
            assert_eq!(s.mode, Mode::Phosphor);
            assert_eq!(s.fps, 240);
            assert!(!s.enabled);
            assert!(!json::to_string(&s).unwrap().contains("Software"));
        }
    }
    #[test]
    fn monkey_uses_separate_strength() {
        let s = Settings::parse(r#"{"Mode":"Monkey","MonkeyStrength":420}"#).unwrap();
        assert_eq!(s.mode, Mode::Monkey);
        assert_eq!(s.monkey_strength, 300);
        assert_eq!(s.intensity, 0.4);
        assert_eq!(
            Settings::parse(r#"{"Mode":3}"#).unwrap().monkey_strength,
            50
        );
    }
    #[test]
    fn round_trip() {
        let s = Settings::parse("\u{feff}{\"MODE\":\"1\",\"TrailColor\":\"#123456\"}").unwrap();
        assert_eq!(s.mode, Mode::Trail);
        assert_eq!(
            Settings::parse(&json::to_string_pretty(&s).unwrap()),
            Some(s)
        );
        assert!(Settings::parse("{\"Enabled\":null}").is_none());
        assert!(Settings::parse("null").is_none());
    }
}
