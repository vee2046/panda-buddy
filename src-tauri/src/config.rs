//! Persistent configuration: schema version, validation and atomic writes.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Bumped whenever the persisted shape changes; `load` migrates older files.
pub const SCHEMA_VERSION: u32 = 3;

pub const POSES: [&str; 3] = ["sit", "lie", "belly"];
pub const INTERVAL_MIN: f64 = 0.5;
pub const INTERVAL_MAX: f64 = 600.0;
pub const SCALE_MIN: f64 = 0.5;
pub const SCALE_MAX: f64 = 1.8;
pub const DEFAULT_INTERVAL: f64 = 20.0;

pub const DEFAULT_PERSONA: &str = "你是一只刚满三个月的大熊猫幼崽，圆圆软软，说话奶声奶气，句子很短，爱用「嗷呜」「抱抱」「贴贴」这类词。你在安慰一个正在上班的大人：先共情 TA 的累，再用熊猫的方式给一点点暖，不喊口号、不灌鸡汤、不说教、不许提「加油」「努力」「内卷」这类词。每次只说一到两句，不超过 40 个字。";

const OPENAI_DEFAULT: (&str, &str) = (
    "https://api.minimaxi.com/v1/text/chatcompletion_v2",
    "MiniMax-Text-01",
);
const ANTHROPIC_DEFAULT: (&str, &str) =
    ("https://api.minimaxi.com/anthropic", "MiniMax-M3.1-Flash");

#[derive(Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    /// Schema version of the file on disk.
    pub version: u32,
    pub api_key: String,
    /// `openai` (chat completions) or `anthropic` (messages).
    pub protocol: String,
    pub endpoint: String,
    pub model: String,
    pub persona: String,
    /// Minutes between bubbles.
    pub interval: f64,
    pub quiet_night: bool,
    pub enabled: bool,
    pub autostart: bool,
    pub scale: f64,
    /// Which pose the pet shows. Switching happens from the right-click menu.
    pub pose: String,
    /// Pose -> file name inside `<config dir>/images`.
    pub custom_images: BTreeMap<String, String>,
    pub pos_x: Option<i32>,
    pub pos_y: Option<i32>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            version: SCHEMA_VERSION,
            api_key: String::new(),
            protocol: "openai".into(),
            endpoint: OPENAI_DEFAULT.0.into(),
            model: OPENAI_DEFAULT.1.into(),
            persona: DEFAULT_PERSONA.into(),
            interval: DEFAULT_INTERVAL,
            quiet_night: true,
            enabled: true,
            autostart: false,
            scale: 1.0,
            pose: "sit".into(),
            custom_images: BTreeMap::new(),
            pos_x: None,
            pos_y: None,
        }
    }
}

pub fn defaults_for(protocol: &str) -> (&'static str, &'static str) {
    if protocol == "anthropic" {
        ANTHROPIC_DEFAULT
    } else {
        OPENAI_DEFAULT
    }
}

/// File name only: rejects separators and `..` so a hand-edited config cannot
/// escape `<config dir>/images`.
fn is_plain_file_name(name: &str) -> bool {
    !name.is_empty()
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains("..")
        && !name.starts_with('.')
}

impl Config {
    /// Clamp / repair anything a user (or an older version) could have written.
    pub fn sanitize(&mut self) {
        self.version = SCHEMA_VERSION;
        self.protocol = if self.protocol.trim() == "anthropic" {
            "anthropic".into()
        } else {
            "openai".into()
        };

        self.api_key = self.api_key.trim().to_string();
        let (endpoint, model) = defaults_for(&self.protocol);

        self.endpoint = self.endpoint.trim().to_string();
        if self.endpoint.is_empty() {
            self.endpoint = endpoint.to_string();
        }

        self.model = self.model.trim().to_string();
        if self.model.is_empty() {
            self.model = model.to_string();
        }

        self.persona = self.persona.trim().to_string();
        if self.persona.is_empty() {
            self.persona = DEFAULT_PERSONA.to_string();
        }

        if !self.interval.is_finite() || !(INTERVAL_MIN..=INTERVAL_MAX).contains(&self.interval) {
            self.interval = DEFAULT_INTERVAL;
        }

        if !self.scale.is_finite() || !(SCALE_MIN..=SCALE_MAX).contains(&self.scale) {
            self.scale = 1.0;
        }

        if !POSES.contains(&self.pose.as_str()) {
            self.pose = "sit".into();
        }

        self.custom_images
            .retain(|pose, name| POSES.contains(&pose.as_str()) && is_plain_file_name(name));

        if self.pos_x.is_none() || self.pos_y.is_none() {
            self.pos_x = None;
            self.pos_y = None;
        }
    }

    pub fn has_api_key(&self) -> bool {
        !self.api_key.trim().is_empty()
    }
}

pub fn config_file(dir: &Path) -> PathBuf {
    dir.join("config.json")
}

/// Reads the file, falling back to defaults. Never panics on malformed JSON:
/// a half-written file means "run with defaults", not "crash on launch".
pub fn load(dir: &Path) -> Config {
    let mut cfg = fs::read_to_string(config_file(dir))
        .ok()
        .and_then(|raw| serde_json::from_str::<Config>(&raw).ok())
        .unwrap_or_default();
    cfg.sanitize();
    cfg
}

/// Write to a temp file, fsync, then rename: a crash mid-write leaves the
/// previous good config in place instead of a truncated one.
pub fn save(dir: &Path, cfg: &Config) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let tmp = dir.join("config.json.tmp");
    let body = serde_json::to_string_pretty(cfg).map_err(std::io::Error::other)?;
    {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(body.as_bytes())?;
        file.sync_all()?;
    }
    fs::rename(&tmp, config_file(dir))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_pose_falls_back_to_sit() {
        let mut cfg = Config {
            pose: "../etc/passwd".into(),
            ..Config::default()
        };
        cfg.sanitize();
        assert_eq!(cfg.pose, "sit");

        cfg.pose = "belly".into();
        cfg.sanitize();
        assert_eq!(cfg.pose, "belly");
    }

    #[test]
    fn defaults_are_valid() {
        let mut cfg = Config::default();
        cfg.sanitize();
        assert_eq!(cfg.version, SCHEMA_VERSION);
        assert_eq!(cfg.protocol, "openai");
        assert!((INTERVAL_MIN..=INTERVAL_MAX).contains(&cfg.interval));
        assert!((SCALE_MIN..=SCALE_MAX).contains(&cfg.scale));
        assert!(!cfg.has_api_key());
    }

    #[test]
    fn out_of_range_values_are_repaired() {
        let mut cfg = Config {
            interval: 0.0,
            scale: 9.0,
            protocol: "grpc".into(),
            endpoint: "   ".into(),
            model: "".into(),
            persona: " ".into(),
            ..Config::default()
        };
        cfg.sanitize();
        assert_eq!(cfg.interval, DEFAULT_INTERVAL);
        assert_eq!(cfg.scale, 1.0);
        assert_eq!(cfg.protocol, "openai");
        assert_eq!(cfg.endpoint, OPENAI_DEFAULT.0);
        assert_eq!(cfg.model, OPENAI_DEFAULT.1);
        assert_eq!(cfg.persona, DEFAULT_PERSONA);
    }

    #[test]
    fn anthropic_keeps_its_own_defaults() {
        let mut cfg = Config {
            protocol: "anthropic".into(),
            endpoint: "".into(),
            model: "".into(),
            ..Config::default()
        };
        cfg.sanitize();
        assert_eq!(cfg.endpoint, ANTHROPIC_DEFAULT.0);
        assert_eq!(cfg.model, ANTHROPIC_DEFAULT.1);
    }

    #[test]
    fn custom_images_are_sandboxed_to_known_poses_and_names() {
        let mut cfg = Config::default();
        cfg.custom_images.insert("sit".into(), "sit.png".into());
        cfg.custom_images
            .insert("belly".into(), "../evil.png".into());
        cfg.custom_images.insert("dance".into(), "x.png".into());
        cfg.custom_images.insert("lie".into(), "a/b.png".into());
        cfg.sanitize();
        assert_eq!(cfg.custom_images.len(), 1);
        assert_eq!(
            cfg.custom_images.get("sit").map(String::as_str),
            Some("sit.png")
        );
    }

    #[test]
    fn half_a_position_is_dropped() {
        let mut cfg = Config {
            pos_x: Some(10),
            pos_y: None,
            ..Config::default()
        };
        cfg.sanitize();
        assert!(cfg.pos_x.is_none() && cfg.pos_y.is_none());
    }

    #[test]
    fn round_trip_through_disk() {
        let dir = std::env::temp_dir().join(format!("pb-config-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut cfg = Config {
            api_key: "  sk-test  ".into(),
            interval: 3.5,
            scale: 1.25,
            pos_x: Some(120),
            pos_y: Some(340),
            ..Config::default()
        };
        cfg.sanitize();
        save(&dir, &cfg).expect("save");
        let back = load(&dir);
        assert_eq!(back.api_key, "sk-test");
        assert_eq!(back.interval, 3.5);
        assert_eq!(back.scale, 1.25);
        assert_eq!((back.pos_x, back.pos_y), (Some(120), Some(340)));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn malformed_file_falls_back_to_defaults() {
        let dir = std::env::temp_dir().join(format!("pb-bad-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(config_file(&dir), "{ not json").unwrap();
        let cfg = load(&dir);
        assert_eq!(cfg.version, SCHEMA_VERSION);
        assert_eq!(cfg.interval, DEFAULT_INTERVAL);
        let _ = fs::remove_dir_all(&dir);
    }
}
