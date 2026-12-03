//! The draft the Options window edits. Apply and OK turn it into the saved `Config`; Cancel and
//! closing drop it.
use kbach_core::{
    config::{default_excluded, Config},
    location::{Root, SearchLocation},
};
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// Everything but the locations' exclusions, which `excluded` holds for all of them.
    pub config: Config,
    /// The locations offered: this machine's drives, then the folders added.
    pub choices: Vec<SearchLocation>,
    /// Folders skipped in every location.
    pub excluded: Vec<PathBuf>,
}

impl Settings {
    pub fn new(config: &Config, drives: Vec<SearchLocation>) -> Self {
        let mut choices = drives;
        for location in &config.locations {
            if !choices.iter().any(|c| c.id == location.id) {
                choices.push(location.clone());
            }
        }
        Self {
            excluded: config
                .locations
                .first()
                .map(|l| l.excluded.clone())
                .unwrap_or_else(default_excluded),
            config: config.clone(),
            choices,
        }
    }

    pub fn is_on(&self, choice: usize) -> bool {
        self.choices
            .get(choice)
            .is_some_and(|c| self.config.locations.iter().any(|l| l.id == c.id))
    }

    /// Folders can be removed from the list; drives can only be switched off.
    pub fn removable(&self, choice: usize) -> bool {
        self.choices
            .get(choice)
            .is_some_and(|c| matches!(c.root, Root::Folder(_)))
    }

    pub fn set_location(&mut self, choice: usize, on: bool) {
        let Some(location) = self.choices.get(choice) else {
            return;
        };
        self.config.locations.retain(|l| l.id != location.id);
        if on {
            self.config.locations.push(location.clone());
        }
    }

    pub fn add_folder(&mut self, location: SearchLocation) {
        if !self.choices.iter().any(|c| c.id == location.id) {
            self.choices.push(location.clone());
        }
        if !self.config.locations.iter().any(|l| l.id == location.id) {
            self.config.locations.push(location);
        }
    }

    pub fn remove_folder(&mut self, choice: usize) {
        if !self.removable(choice) {
            return;
        }
        let location = self.choices.remove(choice);
        self.config.locations.retain(|l| l.id != location.id);
    }

    /// The config to save: every chosen location skips the excluded folders.
    pub fn to_config(&self) -> Config {
        let mut config = self.config.clone();
        let excluded: Vec<PathBuf> = self
            .excluded
            .iter()
            .filter(|p| !p.as_os_str().is_empty())
            .cloned()
            .collect();
        for location in &mut config.locations {
            location.excluded = excluded.clone();
        }
        config
    }

    /// Saving reindexes only when the locations or their excluded folders changed.
    pub fn needs_reindex(&self, saved: &Config) -> bool {
        self.to_config().locations != saved.locations
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kbach_core::config::ThemeChoice;

    fn drive(serial: u32) -> SearchLocation {
        SearchLocation {
            id: format!("volume-{serial:08x}"),
            root: Root::Volume {
                serial,
                label: "Data".into(),
                mount: Some(PathBuf::from("D:\\")),
            },
            excluded: default_excluded(),
        }
    }

    fn folder(name: &str) -> SearchLocation {
        SearchLocation {
            id: format!("folder-{name}"),
            root: Root::Folder(PathBuf::from(name)),
            excluded: default_excluded(),
        }
    }

    #[test]
    fn theme_and_toggles_save_without_a_reindex() {
        let saved = Config {
            locations: vec![drive(1)],
            ..Config::default()
        };
        let mut draft = Settings::new(&saved, vec![drive(1)]);
        draft.config.theme = ThemeChoice::Dark;
        draft.config.recent_sources.downloads = false;
        assert!(!draft.needs_reindex(&saved));
        assert_eq!(draft.to_config().theme, ThemeChoice::Dark);
    }

    #[test]
    fn locations_and_excluded_folders_reindex() {
        let saved = Config {
            locations: vec![drive(1), folder("Projects")],
            ..Config::default()
        };
        let mut draft = Settings::new(&saved, vec![drive(1), drive(2)]);
        assert_eq!(draft.choices.len(), 3);
        assert!(draft.is_on(0) && !draft.is_on(1) && draft.is_on(2));
        assert!(!draft.removable(0) && draft.removable(2));

        let mut on = draft.clone();
        on.set_location(1, true);
        assert!(on.needs_reindex(&saved));

        let mut excluded = draft.clone();
        excluded.excluded.push(PathBuf::from("Archive"));
        assert!(excluded.needs_reindex(&saved));
        assert!(excluded
            .to_config()
            .locations
            .iter()
            .all(|l| l.excluded.contains(&PathBuf::from("Archive"))));

        draft.remove_folder(0);
        assert_eq!(draft.choices.len(), 3, "drives are only switched off");
        draft.remove_folder(2);
        assert_eq!(draft.choices.len(), 2);
        assert_eq!(draft.to_config().locations, vec![drive(1)]);
        draft.add_folder(folder("Notes"));
        assert!(draft.is_on(2));
    }
}
