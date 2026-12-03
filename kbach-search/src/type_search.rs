//! Type-to-search in File Explorer: when typing in a folder opens the panel, what the panel
//! lists, and where it goes. Platform-independent, so it is unit-tested on any host.
use crate::{display_path, elide_middle, history};
use std::{
    collections::{HashSet, VecDeque},
    path::{Path, PathBuf, MAIN_SEPARATOR_STR},
    time::{Duration, Instant},
};

/// The panel's width (logical px).
pub const WIDTH: f32 = 440.0;
/// The gap between the panel and the right and bottom edges of the Explorer frame (logical px).
pub const MARGIN: f32 = 16.0;
/// Rows shown before the list scrolls; each has a Ctrl+1..9 shortcut.
pub const VISIBLE_ROWS: usize = 9;
/// Rows listed at most.
pub const MAX_ROWS: usize = 50;
/// How many folder levels below the Explorer window's folder the walk lists.
pub const DEPTH: usize = 3;
/// The walk stops after this many entries, or after `BUDGET`.
pub const CAP: usize = 5000;
pub const BUDGET: Duration = Duration::from_millis(150);
/// A folder walked longer ago than this is walked again when the panel opens on it.
pub const STALE: Duration = Duration::from_secs(30);

/// Typing opens the panel only while the keyboard is in a File Explorer window's file list: the
/// `DirectUIHWND` under `SHELLDLL_DefView`. Never the address bar, the search box, a rename box,
/// the navigation pane or the ribbon.
pub fn in_file_list(foreground: &str, focus: &str, focus_parent: &str) -> bool {
    foreground == "CabinetWClass" && focus == "DirectUIHWND" && focus_parent == "SHELLDLL_DefView"
}

/// Text a key typed that starts a search: visible characters only, so Space (and the Khmer
/// layout's zero-width space), Enter, Tab, Backspace and Esc keep their Explorer meaning.
pub fn starts_search(text: &str) -> bool {
    !text.is_empty()
        && text.chars().all(|c| {
            !c.is_control()
                && !c.is_whitespace()
                && !matches!(c, '\u{200B}'..='\u{200D}' | '\u{2060}' | '\u{FEFF}')
        })
}

/// Text a key typed that joins the box of a panel still opening: any text but control characters,
/// so a space between words reaches the box as it would once the panel holds the keyboard.
pub fn joins_search(text: &str) -> bool {
    !text.is_empty() && !text.chars().any(char::is_control)
}

/// An entry under the Explorer window's folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    /// The folder holding it, relative to the Explorer window's folder; empty in that folder.
    pub parent: String,
    pub path: PathBuf,
    pub folder: bool,
}

/// Lists the folder's entries, then its subfolders' breadth-first down to `depth` levels below
/// it, stopping at `cap` entries or once `budget` has passed. Links are listed, never followed.
pub fn walk(folder: &Path, depth: usize, cap: usize, budget: Duration) -> Vec<Entry> {
    let deadline = Instant::now() + budget;
    let mut entries = Vec::new();
    let mut queue = VecDeque::from([(folder.to_path_buf(), String::new(), 0)]);
    while let Some((dir, parent, level)) = queue.pop_front() {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut found: Vec<(String, PathBuf, bool)> = read
            .flatten()
            .map(|e| {
                let folder = e.file_type().is_ok_and(|t| t.is_dir());
                (
                    e.file_name().to_string_lossy().into_owned(),
                    e.path(),
                    folder,
                )
            })
            .collect();
        found.sort_by_key(|(name, ..)| name.to_lowercase());
        for (name, path, folder) in found {
            if entries.len() >= cap || Instant::now() >= deadline {
                return entries;
            }
            if folder && level < depth {
                let child = if parent.is_empty() {
                    name.clone()
                } else {
                    format!("{parent}{MAIN_SEPARATOR_STR}{name}")
                };
                queue.push_back((path.clone(), child, level + 1));
            }
            entries.push(Entry {
                name,
                parent: parent.clone(),
                path,
                folder,
            });
        }
    }
    entries
}

/// A row found outside the folder walk: a history match or an index file name hit.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub name: String,
    pub spans: Vec<(usize, usize)>,
    pub path: String,
    pub folder: bool,
}

/// A row of the panel.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub name: String,
    pub spans: Vec<(usize, usize)>,
    /// Empty for the folder's own entries, relative in its subfolders, and the absolute folder,
    /// middle-elided, elsewhere.
    pub detail: String,
    pub path: String,
    pub folder: bool,
}

/// Paths longer than this are middle-elided, to fit the row's 170 px detail column.
const DETAIL: usize = 26;

/// The lead an entry of the folder itself has over a subfolder's entry with the same fuzzy score.
const HERE: f32 = 0.05;

/// The panel's rows: the folder's own entries and its subfolders' ranked together by fuzzy score,
/// the folder's own a little ahead (`HERE`), then the history and index rows in their given order.
/// The folder's own entries list every subsequence match; a subfolder's must clear
/// `history::MATCH`, so letters scattered through deep names do not crowd out good matches. One
/// row per path, at most `limit`.
pub fn rows(query: &str, entries: &[Entry], found: Vec<Found>, limit: usize) -> Vec<Hit> {
    let mut local: Vec<(f32, usize, String, Hit)> = entries
        .iter()
        .filter_map(|e| {
            let (score, spans) = history::fuzzy(query, &e.name)?;
            let depth = if e.parent.is_empty() {
                0
            } else {
                1 + e.parent.matches(MAIN_SEPARATOR_STR).count()
            };
            if depth > 0 && score < history::MATCH {
                return None;
            }
            let hit = Hit {
                name: e.name.clone(),
                spans,
                detail: elide_middle(&e.parent, DETAIL),
                path: e.path.to_string_lossy().into_owned(),
                folder: e.folder,
            };
            let rank = if depth == 0 { score + HERE } else { score };
            Some((rank, depth, e.name.to_lowercase(), hit))
        })
        .collect();
    local.sort_by(|a, b| {
        b.0.total_cmp(&a.0)
            .then(a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    let elsewhere = found.into_iter().map(|f| {
        let shown = display_path(&f.path);
        let parent = Path::new(&shown)
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        Hit {
            name: f.name,
            spans: f.spans,
            detail: elide_middle(&parent, DETAIL),
            path: shown,
            folder: f.folder,
        }
    });
    let mut seen = HashSet::new();
    local
        .into_iter()
        .map(|(.., hit)| hit)
        .chain(elsewhere)
        .filter(|hit| seen.insert(path_key(&hit.path)))
        .take(limit)
        .collect()
}

/// Paths compare without the `\\?\` prefix, and without case on Windows.
fn path_key(path: &str) -> String {
    let path = display_path(path);
    if cfg!(windows) {
        path.to_lowercase()
    } else {
        path
    }
}

/// A window's edges (physical px).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Edges {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// The panel's top-left corner: its bottom-right corner `margin` inside the bottom-right corner
/// of the Explorer frame, the frame first cut to the work area, and never off the work area. It
/// grows upward with its list, up to the work area's top. Physical px.
pub fn panel_origin(frame: Edges, work: Edges, width: i32, height: i32, margin: i32) -> (i32, i32) {
    let right = frame.right.min(work.right) - margin;
    let bottom = frame.bottom.min(work.bottom) - margin;
    let x = (right - width)
        .max(frame.left)
        .min(work.right - width)
        .max(work.left);
    let y = (bottom - height).max(work.top);
    (x, y)
}

/// The first row in view after moving the selection to `selected`, scrolling as little as
/// possible to keep it in view.
pub fn first_visible(selected: usize, first: usize, visible: usize) -> usize {
    if selected < first {
        selected
    } else if selected >= first + visible {
        selected + 1 - visible
    } else {
        first
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_opens_the_panel_only_from_the_file_list() {
        assert!(in_file_list(
            "CabinetWClass",
            "DirectUIHWND",
            "SHELLDLL_DefView"
        ));
        // The navigation pane, the address bar, a rename box, the search box, the ribbon.
        assert!(!in_file_list(
            "CabinetWClass",
            "SysTreeView32",
            "NamespaceTreeControl"
        ));
        assert!(!in_file_list("CabinetWClass", "Edit", "ComboBox"));
        assert!(!in_file_list("CabinetWClass", "Edit", "DirectUIHWND"));
        assert!(!in_file_list(
            "CabinetWClass",
            "DirectUIHWND",
            "UniversalSearchBand"
        ));
        assert!(!in_file_list(
            "CabinetWClass",
            "NetUIHWND",
            "NetUICtrlNotifySink"
        ));
        // A file list in an Open dialog, or the desktop's.
        assert!(!in_file_list("#32770", "DirectUIHWND", "SHELLDLL_DefView"));
        assert!(!in_file_list(
            "Progman",
            "SysListView32",
            "SHELLDLL_DefView"
        ));
    }

    #[test]
    fn only_visible_characters_start_a_search() {
        for text in ["d", "D", "7", "ក", "ោះ", "."] {
            assert!(starts_search(text), "{text:?}");
        }
        for text in ["", " ", "\r", "\t", "\u{8}", "\u{1b}", "\u{200B}", "\u{7f}"] {
            assert!(!starts_search(text), "{text:?}");
        }
    }

    #[test]
    fn spaces_join_the_box_of_an_opening_panel_but_control_keys_do_not() {
        for text in ["d", "ក", " ", "\u{200B}"] {
            assert!(joins_search(text), "{text:?}");
        }
        for text in ["", "\r", "\t", "\u{8}", "\u{1b}", "\u{7f}"] {
            assert!(!joins_search(text), "{text:?}");
        }
    }

    fn entry(parent: &str, name: &str, folder: bool) -> Entry {
        let relative = Path::new(parent).join(name);
        Entry {
            name: name.into(),
            parent: parent.into(),
            path: Path::new("C:").join("kbach").join(relative),
            folder,
        }
    }

    /// A demo copy of kbach-search's install folder, as in the reference capture.
    fn install_folder() -> Vec<Entry> {
        let models = format!("models{MAIN_SEPARATOR_STR}granite-r1-107m");
        vec![
            entry("", "DirectML.dll", false),
            entry("", "kbach-search.exe", false),
            entry("", "models", true),
            entry("", "onnxruntime.dll", false),
            entry("", "onnxruntime_providers_shared.dll", false),
            entry("", "README.txt", false),
            entry("models", "granite-r1-107m", true),
            entry(&models, "model.onnx", false),
            entry(&models, "tokenizer.json", false),
        ]
    }

    #[test]
    fn rows_rank_the_folder_and_its_subfolders_then_elsewhere_one_row_per_path() {
        let entries = install_folder();
        let elsewhere = Path::new("D:")
            .join("Samnang")
            .join("[01] Catalogue 2026")
            .join("Product png");
        let found = vec![
            Found {
                name: "WKing D20.png".into(),
                spans: vec![(6, 7)],
                path: elsewhere
                    .join("WKing D20.png")
                    .to_string_lossy()
                    .into_owned(),
                folder: false,
            },
            // The index finds a file the walk already listed.
            Found {
                name: "DirectML.dll".into(),
                spans: vec![(0, 1)],
                path: entries[0].path.to_string_lossy().into_owned(),
                folder: false,
            },
        ];
        let hits = rows("d", &entries, found, MAX_ROWS);
        let names: Vec<&str> = hits.iter().map(|h| h.name.as_str()).collect();
        assert_eq!(
            names,
            [
                // The folder itself, every subsequence match: the prefix match first, then by
                // score and name. "models" stays, as in the reference.
                "DirectML.dll",
                "onnxruntime.dll",
                "onnxruntime_providers_shared.dll",
                "models",
                "README.txt",
                // model.onnx's scattered "d" in a subfolder is under the match bar. Elsewhere.
                "WKing D20.png",
            ]
        );
        assert_eq!(hits[0].detail, "");
        assert_eq!(hits[0].spans, vec![(0, 1)]);
        assert!(hits[5].detail.contains("...") && hits[5].detail.ends_with("Product png"));
        assert_eq!(hits[5].detail.chars().count(), DETAIL);
        assert_eq!(rows("d", &entries, vec![], 2).len(), 2);
        assert!(rows("xyz", &entries, vec![], MAX_ROWS).is_empty());
    }

    #[test]
    fn a_prefix_match_in_a_subfolder_beats_a_scattered_match_in_the_folder() {
        let hits = rows("mod", &install_folder(), vec![], MAX_ROWS);
        let names: Vec<&str> = hits.iter().map(|h| h.name.as_str()).collect();
        assert_eq!(
            names,
            ["models", "model.onnx", "onnxruntime_providers_shared.dll"]
        );
        assert_eq!(
            hits[1].detail,
            format!("models{MAIN_SEPARATOR_STR}granite-r1-107m")
        );
        assert_eq!(hits[1].spans, vec![(0, 3)]);
        // The same score in the folder and a subfolder: the folder's own entry first.
        let entries = vec![entry("docs", "notes.txt", false), entry("", "notes.txt", false)];
        let hits = rows("notes", &entries, vec![], MAX_ROWS);
        assert_eq!(hits.len(), 2);
        assert_eq!((hits[0].detail.as_str(), hits[1].detail.as_str()), ("", "docs"));
    }

    #[test]
    fn walk_lists_breadth_first_to_the_depth_and_stops_at_the_cap() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let deep = root.join("a").join("b").join("c").join("d");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(root.join("top.txt"), "").unwrap();
        std::fs::write(root.join("a").join("one.txt"), "").unwrap();
        std::fs::write(deep.join("too-deep.txt"), "").unwrap();
        let entries = walk(root, DEPTH, CAP, Duration::from_secs(5));
        let listed: Vec<(String, String)> = entries
            .iter()
            .map(|e| (e.parent.clone(), e.name.clone()))
            .collect();
        let sep = MAIN_SEPARATOR_STR;
        assert_eq!(
            listed,
            [
                ("".into(), "a".into()),
                ("".into(), "top.txt".into()),
                ("a".into(), "b".into()),
                ("a".into(), "one.txt".into()),
                (format!("a{sep}b"), "c".into()),
                (format!("a{sep}b{sep}c"), "d".into()),
            ]
        );
        assert!(entries[0].folder && !entries[1].folder);
        assert_eq!(entries[3].path, root.join("a").join("one.txt"));
        assert_eq!(walk(root, DEPTH, 3, Duration::from_secs(5)).len(), 3);
        assert!(walk(&root.join("missing"), DEPTH, CAP, BUDGET).is_empty());
    }

    #[test]
    fn the_panel_sits_inside_the_frames_bottom_right_corner_and_grows_upward() {
        let work = Edges {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        let frame = Edges {
            left: 200,
            top: 100,
            right: 1400,
            bottom: 900,
        };
        assert_eq!(panel_origin(frame, work, 440, 38, 16), (944, 846));
        assert_eq!(panel_origin(frame, work, 440, 338, 16), (944, 546));
        // A frame past the work area's bottom and right: the panel stays on the work area.
        let off = Edges {
            left: 1700,
            top: 600,
            right: 2100,
            bottom: 1300,
        };
        assert_eq!(panel_origin(off, work, 440, 38, 16), (1480, 986));
        // A list taller than the room above stops at the work area's top.
        assert_eq!(panel_origin(frame, work, 440, 2000, 16), (944, 0));
    }

    #[test]
    fn the_list_scrolls_only_as_far_as_the_selection_needs() {
        assert_eq!(first_visible(0, 0, 9), 0);
        assert_eq!(first_visible(8, 0, 9), 0);
        assert_eq!(first_visible(9, 0, 9), 1);
        assert_eq!(first_visible(20, 3, 9), 12);
        assert_eq!(first_visible(2, 5, 9), 2);
    }
}
