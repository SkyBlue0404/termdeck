//! Preset command groups, loaded from `~/.config/termdeck/config.json`.
//!
//! A group is what the bottom bar shows at once, so one project can have its
//! own set of commands without crowding the others.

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
pub struct Config {
    #[serde(default)]
    pub groups: Vec<Group>,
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
        }
    }
}

fn path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"));
    base.join("termdeck").join("config.json")
}

/// Read the user's config, writing the defaults out on first run so the
/// file is there to edit.
pub fn load() -> Config {
    let path = path();
    if let Ok(text) = std::fs::read_to_string(&path) {
        if let Ok(config) = serde_json::from_str::<Config>(&text) {
            return config;
        }
    }
    let config = Config::default();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string_pretty(&config) {
        let _ = std::fs::write(&path, text);
    }
    config
}
