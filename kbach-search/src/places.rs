//! The places the first-run window offers to search: the user's Documents, Desktop and Downloads
//! folders, then each drive, then any folder the user browses to.
use kbach_core::location::SearchLocation;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaceKind {
    Folder,
    Drive,
}

/// One tile: the location it stands for, its two lines of text, and whether it is picked.
#[derive(Clone, Debug)]
pub struct Place {
    pub location: SearchLocation,
    pub label: String,
    pub detail: String,
    pub kind: PlaceKind,
    pub checked: bool,
}

/// The tiles in order: each named folder that exists, picked, then each drive with its detail
/// line, not picked.
pub fn offered(
    folders: impl IntoIterator<Item = (&'static str, PathBuf)>,
    drives: impl IntoIterator<Item = (SearchLocation, String)>,
) -> Vec<Place> {
    let mut places: Vec<Place> = folders
        .into_iter()
        .filter_map(|(label, path)| {
            Some(Place {
                location: SearchLocation::folder(&path).ok()?,
                label: label.into(),
                detail: crate::display_path(&path.to_string_lossy()),
                kind: PlaceKind::Folder,
                checked: true,
            })
        })
        .collect();
    places.extend(drives.into_iter().map(|(location, detail)| Place {
        label: location.mount().map(drive_label).unwrap_or_default(),
        location,
        detail,
        kind: PlaceKind::Drive,
        checked: false,
    }));
    places
}

/// A folder the user browsed to: picks its tile when it is already offered, else adds it picked.
pub fn add_folder(places: &mut Vec<Place>, location: SearchLocation) {
    if let Some(place) = places.iter_mut().find(|p| p.location.id == location.id) {
        place.checked = true;
        return;
    }
    let path = location.mount().map(Path::to_path_buf).unwrap_or_default();
    places.push(Place {
        label: crate::history::file_name(&path),
        detail: crate::display_path(&path.to_string_lossy()),
        location,
        kind: PlaceKind::Folder,
        checked: true,
    });
}

/// The locations of the picked tiles, to search.
pub fn chosen(places: &[Place]) -> Vec<SearchLocation> {
    places
        .iter()
        .filter(|p| p.checked)
        .map(|p| p.location.clone())
        .collect()
}

/// "Drive D:" for the drive mounted at `D:\`.
pub fn drive_label(mount: &Path) -> String {
    let letter = mount.to_string_lossy();
    format!("Drive {}", letter.trim_end_matches(['\\', '/']))
}

/// A drive's detail line: its volume label and size, such as "Data, 412 GB".
pub fn drive_detail(label: &str, bytes: u64) -> String {
    let size = match bytes {
        0 => String::new(),
        b if b >= 1_000_000_000_000 => format!("{:.1} TB", b as f64 / 1e12),
        b => format!("{} GB", (b as f64 / 1e9).round()),
    };
    match (label.trim(), size.as_str()) {
        ("", size) => size.into(),
        (label, "") => label.into(),
        (label, size) => format!("{label}, {size}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kbach_core::location::Root;

    fn drive(letter: &str) -> SearchLocation {
        SearchLocation {
            id: format!("volume-{letter}"),
            root: Root::Volume {
                serial: 1,
                label: String::new(),
                mount: Some(PathBuf::from(format!("{letter}:\\"))),
            },
            excluded: vec![],
        }
    }

    #[test]
    fn named_folders_that_exist_come_first_and_picked_then_drives_unpicked() {
        let home = tempfile::tempdir().unwrap();
        let documents = home.path().join("Documents");
        std::fs::create_dir(&documents).unwrap();
        let places = offered(
            [
                ("Documents", documents.clone()),
                ("Desktop", home.path().join("Desktop")),
            ],
            [(drive("D"), "Data, 412 GB".to_string())],
        );
        let shown: Vec<_> = places
            .iter()
            .map(|p| (p.label.as_str(), p.kind, p.checked))
            .collect();
        assert_eq!(
            shown,
            [
                ("Documents", PlaceKind::Folder, true),
                ("Drive D:", PlaceKind::Drive, false)
            ]
        );
        assert_eq!(places[0].detail, documents.to_string_lossy());
        assert_eq!(places[1].detail, "Data, 412 GB");
        assert_eq!(chosen(&places), [places[0].location.clone()]);
    }

    #[test]
    fn browsing_to_a_folder_picks_it_once() {
        let home = tempfile::tempdir().unwrap();
        let work = home.path().join("Work");
        std::fs::create_dir(&work).unwrap();
        let mut places = offered([], [(drive("D"), String::new())]);
        add_folder(&mut places, SearchLocation::folder(&work).unwrap());
        places[1].checked = false;
        add_folder(&mut places, SearchLocation::folder(&work).unwrap());
        assert_eq!(places.len(), 2);
        assert_eq!(places[1].label, "Work");
        assert_eq!(chosen(&places), [places[1].location.clone()]);
    }

    #[test]
    fn drive_lines_name_the_letter_label_and_size() {
        assert_eq!(drive_label(Path::new("D:\\")), "Drive D:");
        assert_eq!(drive_detail("Data", 412_300_000_000), "Data, 412 GB");
        assert_eq!(drive_detail("", 2_000_000_000_000), "2.0 TB");
        assert_eq!(drive_detail("USB", 0), "USB");
    }
}
