//! Saved servers and preset command groups, in
//! `~/.config/termdeck/config.json`.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Preset {
    pub label: String,
    pub command: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Group {
    pub name: String,
    pub commands: Vec<Preset>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Server {
    pub name: String,
    /// ssh, telnet, serial, rdp or vnc.
    #[serde(default)]
    pub kind: String,
    /// Host name, IP address, or the device for a serial connection.
    #[serde(default)]
    pub host: String,
    /// Port, or the baud rate for a serial connection.
    #[serde(default)]
    pub port: String,
    #[serde(default)]
    pub user: String,
    /// Kept in the local config file; only used by ssh.
    #[serde(default)]
    pub password: String,
    /// Older configs stored one `user@host` line here.
    #[serde(default)]
    pub target: String,
}

fn default_font() -> f64 {
    13.0
}

fn default_scale() -> f64 {
    100.0
}

fn default_true() -> bool {
    true
}

fn default_theme() -> String {
    "simple".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub groups: Vec<Group>,
    #[serde(default)]
    pub servers: Vec<Server>,
    /// Font size of the file lists, in points. Kept for older configs.
    #[serde(default = "default_font")]
    pub file_font_px: f64,
    /// Font size of the preset command buttons, in points. Kept for older
    /// configs; new configs use `scale_percent`.
    #[serde(default = "default_font")]
    pub preset_font_px: f64,
    /// Scales the file lists, preset buttons and their padding, in percent.
    #[serde(default = "default_scale")]
    pub scale_percent: f64,
    #[serde(default = "default_true")]
    pub show_upload: bool,
    #[serde(default = "default_true")]
    pub show_download: bool,
    #[serde(default = "default_true")]
    pub show_delete: bool,
    #[serde(default = "default_true")]
    pub show_copy: bool,
    #[serde(default = "default_true")]
    pub show_cut: bool,
    #[serde(default = "default_true")]
    pub show_paste: bool,
    /// simple, tech or dark.
    #[serde(default = "default_theme")]
    pub theme: String,
}

impl Default for Config {
    fn default() -> Self {
        let group = |name: &str, commands: &[(&str, &str)]| Group {
            name: name.into(),
            commands: commands
                .iter()
                .map(|(label, command)| Preset {
                    label: (*label).into(),
                    command: (*command).into(),
                })
                .collect(),
        };
        Self {
            groups: vec![
                group(
                    "通用",
                    &[
                        ("当前目录", "pwd"),
                        ("列出全部", "ls -la"),
                        ("磁盘", "df -h"),
                        ("内存", "free -h"),
                        ("进程", "top"),
                    ],
                ),
                group(
                    "Git",
                    &[
                        ("状态", "git status"),
                        ("拉取", "git pull --rebase"),
                        ("最近提交", "git log --oneline -10"),
                        ("差异", "git diff"),
                    ],
                ),
                group(
                    "服务",
                    &[
                        ("服务状态", "systemctl status"),
                        ("日志", "journalctl -xe"),
                        ("容器", "docker ps"),
                    ],
                ),
            ],
            servers: Vec::new(),
            file_font_px: default_font(),
            preset_font_px: default_font(),
            scale_percent: default_scale(),
            show_upload: true,
            show_download: true,
            show_delete: true,
            show_copy: true,
            show_cut: true,
            show_paste: true,
            theme: default_theme(),
        }
    }
}

fn path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config")
        });
    base.join("termdeck").join("config.json")
}

pub fn load() -> Config {
    let path = path();
    if let Ok(text) = std::fs::read_to_string(&path) {
        if let Ok(config) = serde_json::from_str::<Config>(&text) {
            return config;
        }
    }
    let config = Config::default();
    save(&config);
    config
}

pub fn save(config: &Config) {
    let path = path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string_pretty(config) {
        let _ = std::fs::write(&path, text);
    }
}
