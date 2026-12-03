//! Editable search locations and launcher preferences.
use crate::location::SearchLocation;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
pub fn default_excluded() -> Vec<PathBuf> {
    [
        "Windows",
        "Program Files",
        "Program Files (x86)",
        "ProgramData",
        "AppData",
        "$Recycle.Bin",
        "System Volume Information",
        "node_modules",
        ".git",
        "target",
        "__pycache__",
    ]
    .into_iter()
    .map(PathBuf::from)
    .collect()
}
/// The file types kbach-search finds, as Gety does: office documents, text, web pages and images.
/// Programs, libraries, logs and caches are never listed, so they cost nothing to walk past.
pub const DOCUMENT_EXTENSIONS: &[&str] = &[
    "txt", "md", "csv", "rtf", "pdf", "doc", "docx", "odt", "xls", "xlsx", "xlsm", "ods", "ppt",
    "pptx", "odp", "wps", "et", "dps", "html", "htm", "jpg", "jpeg", "png", "tif", "tiff", "bmp",
    "webp", "gif", "avif", "heic",
];
/// The Appearance option: Light (the default), Dark, or whatever Windows apps use.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    #[default]
    Light,
    Dark,
    System,
}
/// Where the launcher's recent files come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecentSources {
    /// Files opened from kbach-search and picked in the Explorer bar.
    pub kbach: bool,
    pub windows_recent: bool,
    pub downloads: bool,
    pub desktop: bool,
}
impl Default for RecentSources {
    fn default() -> Self {
        Self {
            kbach: true,
            windows_recent: true,
            downloads: true,
            desktop: true,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub locations: Vec<SearchLocation>,
    /// Find by meaning: off until switched on in Options, which downloads the model.
    pub meaning_search: bool,
    pub force_cpu: bool,
    pub start_with_windows: bool,
    pub theme: ThemeChoice,
    /// Show recent files before anything is typed.
    pub suggest_recent: bool,
    pub recent_sources: RecentSources,
    /// Typing in a File Explorer folder opens the type-to-search panel. Config files written
    /// before it name it `explorer_bar`, the docked bar it replaced.
    #[serde(alias = "explorer_bar")]
    pub explorer_type_search: bool,
    /// Dock the launcher bar under Open and Save dialogs.
    pub dialog_bar: bool,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            locations: vec![],
            meaning_search: false,
            force_cpu: false,
            start_with_windows: false,
            theme: ThemeChoice::Light,
            suggest_recent: true,
            recent_sources: RecentSources::default(),
            explorer_type_search: true,
            dialog_bar: true,
        }
    }
}
impl Config {
    pub fn path() -> PathBuf {
        #[cfg(windows)]
        let base = PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default());
        #[cfg(not(windows))]
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config")
            });
        base.join("kbach-search/config.toml")
    }
    pub fn load(path: &std::path::Path) -> Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(s) => Ok(toml::from_str(&s)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }
    pub fn save(&self, path: &std::path::Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, toml::to_string_pretty(self)?)?;
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_config_written_before_the_theme_option_still_loads_light() {
        let old = "force_cpu = true\nstart_with_windows = false\nlocations = []\n";
        let config: Config = toml::from_str(old).unwrap();
        assert!(config.force_cpu);
        assert!(
            !config.meaning_search,
            "meaning search is opt-in, also after an upgrade"
        );
        assert_eq!(config.theme, ThemeChoice::Light);
        assert!(config.suggest_recent && config.recent_sources.windows_recent);
        assert!(config.explorer_type_search && config.dialog_bar);
        let round: Config =
            toml::from_str(&toml::to_string_pretty(&Config { theme: ThemeChoice::System, ..config }).unwrap())
                .unwrap();
        assert_eq!(round.theme, ThemeChoice::System);
    }
    #[test]
    fn the_old_explorer_bar_switch_carries_over_to_type_to_search() {
        let old: Config = toml::from_str("explorer_bar = false\n").unwrap();
        assert!(!old.explorer_type_search && old.dialog_bar);
        let saved = toml::to_string_pretty(&old).unwrap();
        assert!(saved.contains("explorer_type_search = false") && !saved.contains("explorer_bar"));
    }
}
