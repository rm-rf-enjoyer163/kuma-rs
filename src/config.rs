use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

pub const SAMPLE_CONFIG_TOML: &str = include_str!("../examples/monitors.toml");

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AppConfig {
    #[serde(default)]
    pub server: ServerSection,
    #[serde(default)]
    pub alerts: Option<AlertConfig>,
    #[serde(default)]
    pub monitors: Vec<MonitorConfig>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ServerSection {
    #[serde(default = "default_title")]
    pub title: String,
    #[serde(default = "default_host")]
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
}

impl Default for ServerSection {
    fn default() -> Self {
        Self {
            title: default_title(),
            host: default_host(),
            port: default_port(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AlertConfig {
    pub webhook_url: String,
    #[serde(default = "default_alert_format")]
    pub format: String, // "generic" | "discord" | "slack"
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct MonitorConfig {
    pub id: String,
    pub name: String,
    #[serde(default = "default_kind")]
    pub kind: String, // "http" | "tcp"
    pub target: String,
    #[serde(default = "default_interval")]
    pub interval_secs: u64,
    #[serde(default = "default_timeout")]
    pub timeout_secs: u64,
    #[serde(default)]
    pub expect_status: Option<u16>,
    #[serde(default)]
    pub expect_body: Option<String>,
}

fn default_title() -> String {
    "Infrastructure Status".to_string()
}

fn default_host() -> String {
    "127.0.0.1".to_string()
}

fn default_port() -> u16 {
    3001
}

fn default_alert_format() -> String {
    "generic".to_string()
}

fn default_kind() -> String {
    "http".to_string()
}

fn default_interval() -> u64 {
    30
}

fn default_timeout() -> u64 {
    8
}

pub fn load_config(path: Option<&Path>) -> Result<AppConfig, String> {
    let raw = match path {
        Some(p) => fs::read_to_string(p)
            .map_err(|e| format!("Failed to read config '{}': {e}", p.display()))?,
        None => SAMPLE_CONFIG_TOML.to_string(),
    };
    let cfg: AppConfig =
        toml::from_str(&raw).map_err(|e| format!("Failed to parse monitors TOML: {e}"))?;
    if cfg.monitors.is_empty() {
        return Err("Config contains zero [[monitors]] entries".to_string());
    }
    Ok(cfg)
}
