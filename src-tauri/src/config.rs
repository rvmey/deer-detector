use serde::{Deserialize, Serialize};
use std::path::Path;

/// ONVIF connection details used only to resolve a stream URI into
/// `Settings.rtsp_url`; not consumed by the ffmpeg/pipeline layer directly.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct OnvifSettings {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub profile_token: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Settings {
    pub model_path: Option<String>,
    pub rtsp_url: String,
    pub confidence_threshold: f32,
    pub iou_threshold: f32,
    pub model_input_size: u32,
    pub target_classes: Vec<String>,
    pub cooldown_seconds: u32,
    pub trigger_command: String,
    pub analysis_fps: u32,
    // `#[serde(default)]` is load-bearing: without it, settings.json files
    // saved before this field existed would fail to parse and silently reset
    // every field to defaults via `load`'s fallback (see
    // `old_settings_without_onvif_field_still_load` below).
    #[serde(default)]
    pub onvif: OnvifSettings,
}

pub fn default_settings() -> Settings {
    Settings {
        model_path: None,
        rtsp_url: String::new(),
        confidence_threshold: 0.5,
        iou_threshold: 0.45,
        model_input_size: 640,
        target_classes: Vec::new(),
        cooldown_seconds: 60,
        trigger_command: String::new(),
        analysis_fps: 5,
        onvif: OnvifSettings::default(),
    }
}

pub fn parse(json: &str) -> Result<Settings, serde_json::Error> {
    serde_json::from_str(json)
}

pub fn serialize(settings: &Settings) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(settings)
}

/// Loads settings from `path`, falling back to defaults if the file doesn't
/// exist yet or fails to parse (e.g. from an older/incompatible schema).
pub fn load(path: &Path) -> Settings {
    match std::fs::read_to_string(path) {
        Ok(contents) => parse(&contents).unwrap_or_else(|_| default_settings()),
        Err(_) => default_settings(),
    }
}

pub fn save(path: &Path, settings: &Settings) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let json = serialize(settings).map_err(std::io::Error::other)?;
    std::fs::write(path, json)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_settings_have_sane_values() {
        let settings = default_settings();
        assert_eq!(settings.confidence_threshold, 0.5);
        assert_eq!(settings.cooldown_seconds, 60);
        assert!(settings.target_classes.is_empty());
    }

    #[test]
    fn round_trips_through_json() {
        let mut settings = default_settings();
        settings.rtsp_url = "rtsp://camera.local/stream".to_string();
        settings.target_classes = vec!["deer".to_string()];

        let json = serialize(&settings).unwrap();
        let parsed = parse(&json).unwrap();

        assert_eq!(settings, parsed);
    }

    #[test]
    fn parse_falls_back_on_invalid_json_via_load() {
        let dir = std::env::temp_dir().join(format!("deer-sentry-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        std::fs::write(&path, "not valid json").unwrap();

        let loaded = load(&path);

        assert_eq!(loaded, default_settings());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_settings_without_onvif_field_still_load() {
        let dir = std::env::temp_dir().join(format!("deer-sentry-test-old-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        std::fs::write(
            &path,
            r#"{
                "model_path": "C:\\models\\deer.onnx",
                "rtsp_url": "rtsp://camera.local/stream",
                "confidence_threshold": 0.5,
                "iou_threshold": 0.45,
                "model_input_size": 640,
                "target_classes": [],
                "cooldown_seconds": 60,
                "trigger_command": "",
                "analysis_fps": 5
            }"#,
        )
        .unwrap();

        let loaded = load(&path);

        assert_eq!(loaded.rtsp_url, "rtsp://camera.local/stream");
        assert_eq!(loaded.onvif, OnvifSettings::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_missing_file_returns_defaults() {
        let path = std::env::temp_dir().join("deer-sentry-does-not-exist-settings.json");
        let _ = std::fs::remove_file(&path);

        let loaded = load(&path);

        assert_eq!(loaded, default_settings());
    }

    #[test]
    fn save_then_load_round_trips() {
        let dir =
            std::env::temp_dir().join(format!("deer-sentry-test-save-{}", std::process::id()));
        let path = dir.join("nested").join("settings.json");
        let mut settings = default_settings();
        settings.cooldown_seconds = 30;

        save(&path, &settings).unwrap();
        let loaded = load(&path);

        assert_eq!(loaded, settings);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
