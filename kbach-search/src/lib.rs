//! Platform-independent launcher behavior.
pub mod bar;
pub mod debug;
pub mod history;
pub mod meaning;
pub mod places;
pub mod preview;
pub mod settings;
pub mod type_search;
pub mod update;
use kbach_core::{
    embed::Device, passage_location::PassageLocation, scan::IndexStage, search::HitRank,
};
use std::time::{Duration, Instant};
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: String,
    pub name: String,
    pub path: String,
    pub source: String,
    /// Where in the file the passage is, such as `sheet 'X' row 7`; empty for filename matches.
    pub location: String,
    pub passage_location: PassageLocation,
    pub passage: String,
    pub rank: HitRank,
    pub name_spans: Vec<(usize, usize)>,
    pub passage_spans: Vec<(usize, usize)>,
    /// Set for a recently opened file or folder: its fuzzy score times frecency. Rows with one
    /// sort first.
    pub recent: Option<f32>,
}
impl Row {
    /// A row for a recent file or folder that no search has found (yet).
    pub fn recent(suggestion: &history::Suggestion) -> Self {
        let path = suggestion.visit.path.to_string_lossy().into_owned();
        Self {
            id: path.clone(),
            name: history::file_name(&suggestion.visit.path),
            path,
            source: RECENT.into(),
            location: String::new(),
            passage_location: PassageLocation::Unspecified,
            passage: String::new(),
            rank: HitRank::default(),
            name_spans: suggestion.spans.clone(),
            passage_spans: vec![],
            recent: Some(suggestion.score),
        }
    }
}
impl Row {
    /// The passage that matched, shown under the row when it is selected: only for a match by the
    /// words inside or by meaning, since a match by name shows in the name.
    pub fn snippet(&self) -> Option<&str> {
        let by_contents = self.source == "Text" || self.source == "Meaning";
        (by_contents && !self.passage.trim().is_empty()).then_some(self.passage.as_str())
    }
}
#[test]
fn only_a_match_by_contents_shows_its_passage() {
    let mut row = tests::row("a", 1);
    row.passage = "Staff on official trips claim a per diem".into();
    assert_eq!(row.snippet(), None);
    row.source = "Text".into();
    assert_eq!(row.snippet(), Some("Staff on official trips claim a per diem"));
    row.source = "Meaning".into();
    assert!(row.snippet().is_some());
    row.passage = "  ".into();
    assert_eq!(row.snippet(), None);
}
/// The `source` of a row that only the history found.
pub const RECENT: &str = "Recent";
#[derive(Clone, Debug, PartialEq)]
pub struct PreviewRequest {
    pub path: String,
    pub query: String,
    pub location: PassageLocation,
    generation: u64,
}

#[derive(Default)]
struct PreviewSelection {
    generation: u64,
    current: Option<PreviewRequest>,
    sheet_tab: Option<String>,
}

impl PreviewSelection {
    fn clear(&mut self) {
        self.current = None;
        self.sheet_tab = None;
    }

    fn request(
        &mut self,
        row: &Row,
        query: &str,
        sheet_tab: Option<String>,
    ) -> Option<PreviewRequest> {
        let same_file = self
            .current
            .as_ref()
            .is_some_and(|r| r.path == row.path && r.query == query);
        if !same_file || sheet_tab.is_some() {
            self.sheet_tab = sheet_tab;
        }
        let location = self.sheet_tab.as_ref().map_or_else(
            || row.passage_location.clone(),
            |name| PassageLocation::Sheet {
                name: name.clone(),
                row: None,
            },
        );
        if same_file
            && self
                .current
                .as_ref()
                .is_some_and(|r| r.location == location)
        {
            return None;
        }
        self.generation += 1;
        let request = PreviewRequest {
            path: row.path.clone(),
            query: query.into(),
            location,
            generation: self.generation,
        };
        self.current = Some(request.clone());
        Some(request)
    }
}

/// Launcher list geometry, shared with `ui/launcher.slint`. The selected row grows by the snippet
/// line when it shows one.
pub const ROW_HEIGHT: f32 = 52.0;
pub const HEADER_HEIGHT: f32 = 30.0;
pub const SNIPPET_HEIGHT: f32 = 22.0;

pub enum Message {
    KeywordResults { query: String, rows: Vec<Row> },
    MeaningResults { query: String, rows: Vec<Row> },
    /// History matches for the query, made on the UI thread on each keystroke.
    Recent { query: String, rows: Vec<Row> },
}
pub struct LauncherModel {
    pub query: String,
    /// What the list shows: recent matches first, then search hits.
    pub rows: Vec<Row>,
    pub selected: Option<String>,
    pub stage: IndexStage,
    pub device: Device,
    /// False while no place to search is chosen. The list then selects nothing on its own and asks
    /// for no preview, so Kbach reads no file before the person has picked where it may read.
    places_chosen: bool,
    preview: PreviewSelection,
    hits: Vec<Row>,
    recent: Vec<Row>,
}
impl Default for LauncherModel {
    fn default() -> Self {
        Self {
            query: String::new(),
            rows: vec![],
            selected: None,
            stage: IndexStage::Idle,
            device: Device::Cpu,
            places_chosen: true,
            preview: PreviewSelection::default(),
            hits: vec![],
            recent: vec![],
        }
    }
}
impl LauncherModel {
    /// Rerunning the same query (as indexing progresses) keeps the rows and selection until new rows arrive.
    pub fn set_query(&mut self, query: String) {
        if query == self.query {
            return;
        }
        self.query = query;
        self.rows.clear();
        self.hits.clear();
        self.recent.clear();
        self.selected = None;
        self.preview.clear();
    }

    pub fn places_chosen(&self) -> bool {
        self.places_chosen
    }

    /// Choosing the first place selects the first row; losing the last one drops the selection.
    pub fn set_places_chosen(&mut self, chosen: bool) {
        if chosen == self.places_chosen {
            return;
        }
        self.places_chosen = chosen;
        self.selected = chosen
            .then(|| self.rows.first().map(|r| r.id.clone()))
            .flatten();
        if self.selected.is_none() {
            self.preview.clear();
        }
    }

    pub fn preview_request(&mut self, sheet_tab: Option<String>) -> Option<PreviewRequest> {
        if !self.places_chosen {
            self.preview.clear();
            return None;
        }
        let Some(row) = self
            .rows
            .iter()
            .find(|r| Some(&r.id) == self.selected.as_ref())
            .or(self.rows.first())
        else {
            self.preview.clear();
            return None;
        };
        self.preview.request(row, &self.query, sheet_tab)
    }

    pub fn accepts_preview(&self, request: &PreviewRequest) -> bool {
        self.preview
            .current
            .as_ref()
            .is_some_and(|current| current.generation == request.generation)
    }
    /// Keyword results replace the hits, meaning results merge into them, and recent matches
    /// replace the recent rows. A hit for a recent path keeps its spans and source and takes the
    /// recent score. Recent rows sort first by score; the rest keep the `HitRank` order. The empty
    /// query lists the recent rows as given, newest first.
    pub fn apply(&mut self, message: Message) {
        let (query, rows) = match message {
            Message::KeywordResults { query, rows } if query == self.query => {
                self.hits.clear();
                (query, rows)
            }
            Message::MeaningResults { query, rows } | Message::KeywordResults { query, rows } => {
                (query, rows)
            }
            Message::Recent { query, rows } => {
                if query == self.query {
                    self.recent = rows;
                }
                (query, vec![])
            }
        };
        if query != self.query {
            return;
        }
        for row in rows {
            if let Some(old) = self.hits.iter_mut().find(|r| r.id == row.id) {
                *old = row;
            } else {
                self.hits.push(row);
            }
        }
        if self.query.trim().is_empty() {
            self.rows = self.recent.clone();
        } else {
            self.rows = self.hits.clone();
            for recent in &self.recent {
                if let Some(hit) = self.rows.iter_mut().find(|r| r.id == recent.id) {
                    hit.recent = recent.recent;
                } else {
                    self.rows.push(recent.clone());
                }
            }
            self.rows.sort_by(|a, b| {
                b.recent
                    .is_some()
                    .cmp(&a.recent.is_some())
                    .then(
                        b.recent
                            .unwrap_or(0.0)
                            .total_cmp(&a.recent.unwrap_or(0.0)),
                    )
                    .then(a.rank.compare(&b.rank))
                    .then(a.id.cmp(&b.id))
            });
        }
        self.rows.truncate(50);
        if !self
            .rows
            .iter()
            .any(|r| Some(&r.id) == self.selected.as_ref())
        {
            self.selected = self
                .places_chosen
                .then(|| self.rows.first().map(|r| r.id.clone()))
                .flatten();
        }
        if self.selected.is_none() {
            self.preview.clear();
        }
    }
    pub fn selected_index(&self) -> usize {
        self.rows
            .iter()
            .position(|r| Some(&r.id) == self.selected.as_ref())
            .unwrap_or(0)
    }
    pub fn selected_row(&self) -> Option<&Row> {
        self.rows.iter().find(|r| Some(&r.id) == self.selected.as_ref())
    }
    /// The group header shown above each row, or "" when the row continues its group.
    pub fn headers(&self) -> Vec<&'static str> {
        let mut last = "";
        let empty = self.query.trim().is_empty();
        self.rows
            .iter()
            .map(|row| {
                let group = if empty || row.recent.is_some() {
                    "Recent"
                } else {
                    "Files"
                };
                if group == last {
                    ""
                } else {
                    last = group;
                    group
                }
            })
            .collect()
    }
    /// Where a row starts in the list, counting the group headers above it, in logical pixels.
    pub fn row_top(&self, index: usize) -> f32 {
        self.headers()
            .iter()
            .take(index + 1)
            .enumerate()
            .map(|(i, h)| {
                let header = if h.is_empty() { 0.0 } else { HEADER_HEIGHT };
                if i < index {
                    header + ROW_HEIGHT
                } else {
                    header
                }
            })
            .sum()
    }
    pub fn move_selection(&mut self, delta: isize) {
        if self.rows.is_empty() {
            return;
        }
        // With nothing selected, either arrow selects the first row.
        let i = match self
            .rows
            .iter()
            .position(|r| Some(&r.id) == self.selected.as_ref())
        {
            Some(i) => (i as isize + delta).clamp(0, self.rows.len() as isize - 1) as usize,
            None => 0,
        };
        self.selected = Some(self.rows[i].id.clone());
    }
    /// Ctrl+1..9 open the first nine rows.
    pub fn shortcut(&self, number: usize) -> Option<&Row> {
        if (1..=9).contains(&number) {
            self.rows.get(number - 1)
        } else {
            None
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyEvent {
    CtrlDown,
    /// Ctrl went down while it was already down: auto-repeat, or the other Ctrl key.
    CtrlRepeat,
    CtrlUp,
    Other,
}
/// What one key event did to a double Ctrl.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gesture {
    None,
    /// A lone Ctrl press and release: the first half of a double Ctrl.
    Tap,
    /// Another key came during the first Ctrl press or, with `between`, within 350 ms after its
    /// release, and cut the double Ctrl short.
    Cancelled { between: bool },
    /// The second Ctrl press of a double Ctrl.
    Summon,
}
#[derive(Default)]
enum SummonState {
    #[default]
    Idle,
    Down,
    /// Held long enough to auto-repeat, or chorded with the other Ctrl key: not a tap.
    Held,
    Released(Instant),
}
#[derive(Default)]
pub struct SummonDetector {
    state: SummonState,
}
impl SummonDetector {
    pub fn on_key(&mut self, event: KeyEvent, now: Instant) -> Gesture {
        use SummonState::*;
        let recent = |t: &Instant| now.saturating_duration_since(*t) <= Duration::from_millis(350);
        let (state, gesture) = match (&self.state, event) {
            (Released(t), KeyEvent::CtrlDown) if recent(t) => (Idle, Gesture::Summon),
            (Released(t), KeyEvent::Other) if recent(t) => {
                (Idle, Gesture::Cancelled { between: true })
            }
            (Down, KeyEvent::Other) => (Idle, Gesture::Cancelled { between: false }),
            (_, KeyEvent::Other) => (Idle, Gesture::None),
            (_, KeyEvent::CtrlRepeat) => (Held, Gesture::None),
            (Down, KeyEvent::CtrlUp) => (Released(now), Gesture::Tap),
            (_, KeyEvent::CtrlUp) => (Idle, Gesture::None),
            // A fresh press, also after a press whose release the hook never saw: Ctrl was up.
            (_, KeyEvent::CtrlDown) => (Down, Gesture::None),
        };
        self.state = state;
        gesture
    }
}
/// The newest value waiting for the UI thread. A producer posts a `take` only when `put` finds the
/// slot empty, so it never has more than one event-loop callback queued however fast it runs.
pub struct Latest<T>(std::sync::Mutex<Option<T>>);
impl<T> Default for Latest<T> {
    fn default() -> Self {
        Self(std::sync::Mutex::new(None))
    }
}
impl<T> Latest<T> {
    /// Stores `value`, merged into one not yet taken. True when the slot was empty: the caller posts a `take`.
    pub fn put(&self, value: T, merge: impl FnOnce(T, T) -> T) -> bool {
        let mut slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let was_empty = slot.is_none();
        *slot = Some(match slot.take() {
            Some(old) => merge(old, value),
            None => value,
        });
        was_empty
    }
    /// Empties the slot, returning what it held.
    pub fn take(&self) -> Option<T> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    pub(crate) fn row(id: &str, tier: u8) -> Row {
        Row {
            id: id.into(),
            name: id.into(),
            path: id.into(),
            source: String::new(),
            location: String::new(),
            passage_location: PassageLocation::Unspecified,
            passage: String::new(),
            rank: HitRank {
                tier,
                ..HitRank::default()
            },
            name_spans: vec![],
            passage_spans: vec![],
            recent: None,
        }
    }
    fn recent(id: &str, score: f32) -> Row {
        Row {
            source: RECENT.into(),
            recent: Some(score),
            ..row(id, 0)
        }
    }
    #[test]
    fn recent_matches_rank_first_and_absorb_hits_for_the_same_file() {
        let mut m = LauncherModel::default();
        m.set_query("cat".into());
        m.apply(Message::Recent {
            query: "cat".into(),
            rows: vec![recent("old", 0.2), recent("hit", 0.9)],
        });
        assert_eq!(m.selected.as_deref(), Some("hit"));
        let mut hit = row("hit", 3);
        hit.source = "Text".into();
        hit.name_spans = vec![(0, 3)];
        m.apply(Message::KeywordResults {
            query: "cat".into(),
            rows: vec![row("best", 5), hit],
        });
        let ids: Vec<&str> = m.rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["hit", "old", "best"]);
        assert_eq!(m.rows[0].source, "Text", "the hit keeps its source and spans");
        assert_eq!(m.rows[0].name_spans, vec![(0, 3)]);
        assert_eq!(m.rows[0].recent, Some(0.9));
        assert_eq!(m.headers(), vec!["Recent", "", "Files"]);
        // A keyword refresh keeps the recent rows; a new query drops them.
        m.apply(Message::KeywordResults {
            query: "cat".into(),
            rows: vec![row("best", 5)],
        });
        assert_eq!(m.rows.len(), 3);
        m.set_query("cats".into());
        assert!(m.rows.is_empty());
    }
    #[test]
    fn the_empty_query_lists_recent_files_newest_first() {
        let mut m = LauncherModel::default();
        m.set_query("x".into());
        m.set_query(String::new());
        m.apply(Message::Recent {
            query: String::new(),
            rows: vec![recent("new", 0.1), recent("older", 0.9)],
        });
        let ids: Vec<&str> = m.rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["new", "older"]);
        assert_eq!(m.headers(), vec!["Recent", ""]);
    }
    #[test]
    fn with_no_place_chosen_nothing_is_selected_or_previewed() {
        let mut m = LauncherModel::default();
        m.set_places_chosen(false);
        m.apply(Message::Recent {
            query: String::new(),
            rows: vec![recent("downloads.png", 0.9), recent("notes.txt", 0.5)],
        });
        assert_eq!(m.rows.len(), 2, "the recent list still shows");
        assert!(m.selected_row().is_none());
        assert!(m.preview_request(None).is_none());
        // An arrow selects the first row, and still no file is read.
        m.move_selection(1);
        assert_eq!(m.selected.as_deref(), Some("downloads.png"));
        assert!(m.preview_request(None).is_none());
        // Choosing a place lets the list select and preview again.
        m.set_places_chosen(true);
        assert_eq!(m.selected.as_deref(), Some("downloads.png"));
        assert_eq!(
            m.preview_request(None).map(|r| r.path),
            Some("downloads.png".into())
        );
    }
    #[test]
    fn selection_survives_merge_and_stale_results_are_dropped() {
        let mut m = LauncherModel::default();
        m.set_query("rent".into());
        m.apply(Message::KeywordResults {
            query: "rent".into(),
            rows: vec![row("a", 3), row("b", 2)],
        });
        m.move_selection(1);
        m.apply(Message::MeaningResults {
            query: "rent".into(),
            rows: vec![row("c", 4)],
        });
        assert_eq!(m.selected.as_deref(), Some("b"));
        m.apply(Message::KeywordResults {
            query: "old".into(),
            rows: vec![],
        });
        assert_eq!(m.rows.len(), 3);
        assert_eq!(m.shortcut(1).map(|r| r.id.as_str()), Some("c"));
        assert_eq!(m.shortcut(3).map(|r| r.id.as_str()), Some("b"));
        assert!(m.shortcut(4).is_none() && m.shortcut(0).is_none());
    }
    #[test]
    fn rerunning_the_same_query_keeps_the_selection() {
        let mut m = LauncherModel::default();
        m.set_query("rent".into());
        m.apply(Message::KeywordResults {
            query: "rent".into(),
            rows: vec![row("a", 3), row("b", 2)],
        });
        m.move_selection(1);
        m.set_query("rent".into());
        m.apply(Message::KeywordResults {
            query: "rent".into(),
            rows: vec![row("a", 3), row("new", 3), row("b", 2)],
        });
        assert_eq!(m.selected.as_deref(), Some("b"));
        m.set_query("rents".into());
        assert!(m.rows.is_empty() && m.selected.is_none());
    }
    #[test]
    fn preview_rejects_completions_after_switching_or_clearing_the_selection() {
        let mut launcher = LauncherModel::default();
        launcher.set_query("rent".into());
        launcher.apply(Message::KeywordResults {
            query: "rent".into(),
            rows: vec![row("a", 3), row("b", 2)],
        });
        let first = launcher.preview_request(None).unwrap();
        launcher.move_selection(1);
        let second = launcher.preview_request(None).unwrap();
        launcher.move_selection(-1);
        let third = launcher.preview_request(None).unwrap();
        assert_eq!(first.path, third.path);
        assert!(!launcher.accepts_preview(&first));
        assert!(!launcher.accepts_preview(&second));
        assert!(launcher.accepts_preview(&third));
        launcher.apply(Message::KeywordResults {
            query: "rent".into(),
            rows: vec![],
        });
        assert!(!launcher.accepts_preview(&third));

        launcher.apply(Message::KeywordResults {
            query: "rent".into(),
            rows: vec![row("a", 3)],
        });
        let fourth = launcher.preview_request(None).unwrap();
        launcher.set_query("lease".into());
        assert!(!launcher.accepts_preview(&fourth));
    }

    #[test]
    fn refreshing_results_keeps_the_selected_sheet_tab() {
        let mut launcher = LauncherModel::default();
        launcher.set_query("rent".into());
        launcher.apply(Message::KeywordResults {
            query: "rent".into(),
            rows: vec![row("a.xlsx", 3)],
        });
        launcher.preview_request(None).unwrap();
        let tab = launcher.preview_request(Some("Staff".into())).unwrap();
        launcher.apply(Message::MeaningResults {
            query: "rent".into(),
            rows: vec![row("a.xlsx", 3)],
        });
        assert!(launcher.preview_request(None).is_none());
        assert!(launcher.accepts_preview(&tab));
    }

    /// Feeds the events 10 ms apart and returns what each did.
    fn gestures(events: &[KeyEvent]) -> Vec<Gesture> {
        let t = Instant::now();
        let mut d = SummonDetector::default();
        events
            .iter()
            .enumerate()
            .map(|(i, &e)| d.on_key(e, t + Duration::from_millis(10 * i as u64)))
            .collect()
    }

    #[test]
    fn summon_requires_release_and_no_intervening_key() {
        use KeyEvent::*;
        let t = Instant::now();
        let mut d = SummonDetector::default();
        assert_eq!(d.on_key(CtrlDown, t), Gesture::None);
        assert_eq!(d.on_key(CtrlUp, t), Gesture::Tap);
        assert_eq!(
            d.on_key(CtrlDown, t + Duration::from_millis(350)),
            Gesture::Summon
        );
        for sequence in [
            // Held until it repeats, an odd or even number of times, then released.
            vec![CtrlDown, CtrlRepeat, CtrlUp, CtrlDown],
            vec![CtrlDown, CtrlRepeat, CtrlRepeat, CtrlUp, CtrlDown],
            vec![CtrlDown, CtrlUp, Other, CtrlDown],
            vec![CtrlDown, Other, CtrlUp, CtrlDown],
        ] {
            assert!(
                !gestures(&sequence).contains(&Gesture::Summon),
                "{sequence:?}"
            );
        }
        let mut d = SummonDetector::default();
        d.on_key(CtrlDown, t);
        d.on_key(CtrlUp, t);
        assert_eq!(
            d.on_key(CtrlDown, t + Duration::from_millis(351)),
            Gesture::None
        );
    }

    #[test]
    fn a_ctrl_release_the_hook_missed_does_not_eat_the_next_double_ctrl() {
        use KeyEvent::*;
        // The first press's release never reached the hook; Ctrl was up again by the next press.
        assert_eq!(
            gestures(&[CtrlDown, CtrlDown, CtrlUp, CtrlDown]).last(),
            Some(&Gesture::Summon)
        );
    }

    #[test]
    fn keys_that_cut_a_double_ctrl_short_are_reported() {
        use KeyEvent::*;
        assert_eq!(
            gestures(&[CtrlDown, CtrlUp, Other, CtrlDown]),
            [
                Gesture::None,
                Gesture::Tap,
                Gesture::Cancelled { between: true },
                Gesture::None
            ]
        );
        assert_eq!(
            gestures(&[CtrlDown, Other, CtrlUp]),
            [
                Gesture::None,
                Gesture::Cancelled { between: false },
                Gesture::None
            ]
        );
        // A key long after a lone tap cuts nothing short.
        let t = Instant::now();
        let mut d = SummonDetector::default();
        d.on_key(CtrlDown, t);
        d.on_key(CtrlUp, t);
        assert_eq!(
            d.on_key(Other, t + Duration::from_millis(351)),
            Gesture::None
        );
    }
    #[test]
    fn latest_posts_once_until_taken() {
        let slot = Latest::default();
        let merge = |(_, a): (u32, bool), (n, b): (u32, bool)| (n, a || b);
        assert!(slot.put((1, true), merge));
        assert!(!slot.put((2, false), merge));
        assert!(!slot.put((3, false), merge));
        assert_eq!(slot.take(), Some((3, true)));
        assert_eq!(slot.take(), None);
        assert!(slot.put((4, false), merge));
        assert_eq!(slot.take(), Some((4, false)));
    }
}

/// Fold location progress using the earliest unfinished stage. Counts never mix stages.
pub fn aggregate_stage<'a>(stages: impl Iterator<Item = &'a IndexStage>) -> IndexStage {
    let stages: Vec<_> = stages.collect();
    if stages.is_empty() {
        return IndexStage::Idle;
    }
    if stages
        .iter()
        .any(|s| matches!(s, IndexStage::Idle | IndexStage::Scanning { .. }))
    {
        return IndexStage::Scanning {
            files_seen: stages
                .iter()
                .map(|s| match s {
                    IndexStage::Scanning { files_seen } => *files_seen,
                    _ => 0,
                })
                .sum(),
        };
    }
    let extract = stages
        .iter()
        .any(|s| matches!(s, IndexStage::Extracting { .. }));
    let mut done = 0;
    let mut total = 0;
    for stage in &stages {
        match stage {
            IndexStage::Extracting { done: d, total: t } if extract => {
                done += d;
                total += t;
            }
            IndexStage::Embedding { done: d, total: t } if !extract => {
                done += d;
                total += t;
            }
            _ => {}
        }
    }
    if extract {
        IndexStage::Extracting { done, total }
    } else if stages
        .iter()
        .any(|s| matches!(s, IndexStage::Embedding { .. }))
    {
        IndexStage::Embedding { done, total }
    } else {
        IndexStage::Ready
    }
}
#[test]
fn aggregate_keeps_counts_in_the_same_stage() {
    let stages = [
        IndexStage::Extracting { done: 2, total: 4 },
        IndexStage::Embedding {
            done: 10,
            total: 20,
        },
    ];
    assert!(matches!(
        aggregate_stage(stages.iter()),
        IndexStage::Extracting { done: 2, total: 4 }
    ));
    assert!(matches!(
        aggregate_stage([IndexStage::Ready, IndexStage::Ready].iter()),
        IndexStage::Ready
    ));
}

/// How far an index run has got, as the first-run window, the launcher's footer and Options show it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexProgress {
    /// Listing the files: how many so far. The total is not known yet.
    Finding { found: usize },
    /// Reading the files listed.
    Reading { read: usize, total: usize },
    /// Every file is read; meaning search has read `done` of `total` documents.
    Embedding { files: usize, done: usize, total: usize },
    /// Every file is read.
    Ready { files: usize },
    /// A run over an index already on disk, looking only for what changed.
    Checking,
}

impl IndexProgress {
    /// The progress of the aggregated `stage`, given the files the run has listed. None before the
    /// run reports.
    pub fn new(stage: &IndexStage, files_seen: usize, checking: bool) -> Option<Self> {
        Some(match *stage {
            IndexStage::Idle => return None,
            IndexStage::Scanning { .. } | IndexStage::Extracting { .. } if checking => Self::Checking,
            IndexStage::Scanning { .. } => Self::Finding { found: files_seen },
            IndexStage::Extracting { done, total } => Self::Reading { read: done, total },
            IndexStage::Embedding { done, total } => Self::Embedding {
                files: files_seen,
                done,
                total,
            },
            IndexStage::Ready => Self::Ready { files: files_seen },
        })
    }

    /// The short line at the right of the launcher's footer.
    pub fn footer(&self) -> String {
        match *self {
            Self::Finding { found } => format!("Found {} files", thousands(found)),
            Self::Reading { read, total } => {
                format!("Reading {} of {}", thousands(read), thousands(total))
            }
            Self::Embedding { files, .. } | Self::Ready { files } if files > 0 => {
                format!("{} files", thousands(files))
            }
            Self::Embedding { .. } | Self::Ready { .. } => "Ready".into(),
            Self::Checking => "Checking for changes…".into(),
        }
    }

    /// The index status in Options, which also says how far meaning search has got.
    pub fn status(&self) -> String {
        match *self {
            Self::Reading { read, total } => {
                format!("Reading {} of {} files", thousands(read), thousands(total))
            }
            Self::Embedding { done, total, .. } => format!(
                "Meaning search ready for {} of {} documents",
                thousands(done),
                thousands(total)
            ),
            Self::Ready { files } if files > 0 => format!("{} files ready", thousands(files)),
            _ => self.footer(),
        }
    }

    /// The first-run window's big count and the words after it, such as `5,250` and
    /// `of 5,250 files read. Done.`
    pub fn count(&self) -> (String, String) {
        match *self {
            Self::Finding { found } => (thousands(found), "files found so far".into()),
            Self::Reading { read, total } => {
                (thousands(read), format!("of {} files read", thousands(total)))
            }
            Self::Embedding { files, .. } | Self::Ready { files } => (
                thousands(files),
                format!("of {} files read. Done.", thousands(files)),
            ),
            Self::Checking => (String::new(), "Checking for changes…".into()),
        }
    }

    /// How much of the bar is filled, from 0 to 1. None while the total is unknown.
    pub fn fraction(&self) -> Option<f32> {
        match *self {
            Self::Finding { .. } | Self::Checking => None,
            Self::Reading { read, total } => Some(read as f32 / total.max(1) as f32),
            Self::Embedding { .. } | Self::Ready { .. } => Some(1.0),
        }
    }
}

#[test]
fn index_progress_reads_the_stages_as_files_found_then_read() {
    let progress = |stage| IndexProgress::new(&stage, 5250, false).unwrap();
    let finding = progress(IndexStage::Scanning { files_seen: 5250 });
    assert_eq!(finding.footer(), "Found 5,250 files");
    assert_eq!(finding.fraction(), None);
    let reading = progress(IndexStage::Extracting {
        done: 1300,
        total: 5200,
    });
    assert_eq!(reading.footer(), "Reading 1,300 of 5,200");
    assert_eq!(
        reading.count(),
        ("1,300".to_string(), "of 5,200 files read".to_string())
    );
    assert_eq!(reading.fraction(), Some(0.25));
    // Meaning search reading the documents still counts every file as read.
    let embedding = progress(IndexStage::Embedding { done: 3, total: 40 });
    assert_eq!(embedding.footer(), "5,250 files");
    assert_eq!(embedding.status(), "Meaning search ready for 3 of 40 documents");
    assert_eq!(embedding.fraction(), Some(1.0));
    let ready = progress(IndexStage::Ready);
    assert_eq!(
        ready.count(),
        ("5,250".to_string(), "of 5,250 files read. Done.".to_string())
    );
    assert_eq!(ready.status(), "5,250 files ready");
    assert_eq!(IndexProgress::new(&IndexStage::Idle, 0, false), None);
}

#[test]
fn a_run_over_an_existing_index_only_checks_for_changes() {
    let checking = IndexProgress::new(&IndexStage::Extracting { done: 1, total: 9 }, 400, true);
    assert_eq!(checking, Some(IndexProgress::Checking));
    assert_eq!(checking.unwrap().footer(), "Checking for changes…");
    let ready = IndexProgress::new(&IndexStage::Ready, 400, true).unwrap();
    assert_eq!(ready.footer(), "400 files");
}

/// Where marked letters show, which sets how they stand out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// On the light window: dark gold.
    Light,
    /// On the dark window: honey.
    Dark,
    /// On a selected row's forest fill: honey, underlined.
    Selected,
}

impl Mark {
    /// The window's mark for the light or dark theme.
    pub fn window(dark: bool) -> Self {
        if dark {
            Self::Dark
        } else {
            Self::Light
        }
    }
}

/// Convert validated UTF-8 evidence spans to Slint's marked-up Markdown text.
pub fn highlight(text: &str, spans: &[(usize, usize)], mark: Mark) -> String {
    fn escape(s: &str) -> String {
        s.chars()
            .flat_map(|c| {
                if "\\`*_{}[]<>()#+-.!&".contains(c) {
                    vec!['\\', c]
                } else {
                    vec![c]
                }
            })
            .collect()
    }
    let mut result = String::new();
    let mut cursor = 0;
    for &(start, end) in spans {
        if start < cursor
            || end < start
            || !text.is_char_boundary(start)
            || !text.is_char_boundary(end)
            || end > text.len()
        {
            continue;
        }
        result.push_str(&escape(&text[cursor..start]));
        let (open, close) = match mark {
            Mark::Light => ("<font color=\"#a8660e\">", "</font>"),
            Mark::Dark => ("<font color=\"#f5c777\">", "</font>"),
            Mark::Selected => ("<u><font color=\"#f5c777\">", "</font></u>"),
        };
        result.push_str(open);
        result.push_str(&escape(&text[start..end]));
        result.push_str(close);
        cursor = end;
    }
    result.push_str(&escape(&text[cursor..]));
    result
}
#[test]
fn highlighting_preserves_khmer_boundaries_and_escapes_markup() {
    assert_eq!(
        highlight("ក<", &[(0, 3), (1, 2)], Mark::Light),
        "<font color=\"#a8660e\">ក</font>\\<"
    );
}
#[test]
fn a_selected_row_underlines_its_marked_letters_in_honey() {
    let marked = highlight("travel-policy.txt", &[(0, 6)], Mark::Selected);
    assert_eq!(
        marked,
        "<u><font color=\"#f5c777\">travel</font></u>\\-policy\\.txt"
    );
    assert!(slint::StyledText::from_markdown(&marked).is_ok());
}

/// Normalize Windows verbatim paths for presentation only.
pub fn display_path(path: &str) -> String {
    if let Some(unc) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else {
        path.strip_prefix(r"\\?\").unwrap_or(path).to_owned()
    }
}

/// The command line that makes explorer.exe open `path`'s folder with `path` selected. Explorer
/// reads `/select,` and the path as one switch, so only the path may be quoted: a quoted
/// `"/select,C:\a b.txt"`, which Rust's own argument quoting produces, opens Documents instead.
pub fn explorer_select_arg(path: &str) -> String {
    format!("/select,\"{}\"", display_path(path))
}

#[test]
fn explorer_select_quotes_only_the_path() {
    assert_eq!(
        explorer_select_arg(r"\\?\D:\tmp\kbach-qa\corpus\Compass planning notes.txt"),
        r#"/select,"D:\tmp\kbach-qa\corpus\Compass planning notes.txt""#
    );
    assert_eq!(
        explorer_select_arg(r"C:\notes.txt"),
        r#"/select,"C:\notes.txt""#
    );
}

#[test]
fn display_paths_hide_verbatim_prefixes() {
    assert_eq!(display_path(r"\\?\C:\Users\file.txt"), r"C:\Users\file.txt");
    assert_eq!(
        display_path(r"\\?\UNC\server\share\file"),
        r"\\server\share\file"
    );
    assert_eq!(display_path("/tmp/file"), "/tmp/file");
}

/// `C:\Users\Admin\Documents\iCare\Grand Text` -> `C:\Users\Admin\Documents...\Grand Text`:
/// Listary's middle ellipsis. The last folder stays whole when it takes at most half the room,
/// and the start of the path fills the rest; a longer last folder keeps 3/5 of the room.
pub fn elide_middle(text: &str, max: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max || max < 5 {
        return text.to_owned();
    }
    let keep = max - 3;
    let last = chars.len() - chars.iter().rposition(|&c| c == '\\' || c == '/').unwrap_or(0);
    let tail = if last <= keep / 2 { last } else { keep - keep * 2 / 5 };
    let head = keep - tail;
    let mut out: String = chars[..head].iter().collect();
    out.push_str("...");
    out.extend(&chars[chars.len() - tail..]);
    out
}

#[test]
fn elide_middle_keeps_both_ends_of_a_folder() {
    assert_eq!(elide_middle(r"C:\Users\Admin", 40), r"C:\Users\Admin");
    let out = elide_middle(r"C:\Users\Admin\Documents\iCare\Grand Text", 38);
    assert_eq!(out, r"C:\Users\Admin\Documents...\Grand Text");
    let out = elide_middle(r"D:\Samnang\Project\Khmer New Year background", 24);
    assert_eq!(out.chars().count(), 24);
    assert_eq!(out, r"D:\Samna...ar background");
    assert_eq!(elide_middle("ឯកសារ​ថ្មី​ទាំងអស់", 10).chars().count(), 10);
}

/// Khmer names are set in the Khmer font at 16 px.
pub fn has_khmer(text: &str) -> bool {
    text.chars()
        .any(|c| ('\u{1780}'..='\u{17FF}').contains(&c) || ('\u{19E0}'..='\u{19FF}').contains(&c))
}

/// `48210` -> `48,210`.
pub fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[test]
fn counts_and_scripts_read_naturally() {
    assert_eq!(thousands(0), "0");
    assert_eq!(thousands(999), "999");
    assert_eq!(thousands(48_210), "48,210");
    assert_eq!(thousands(1_204_000), "1,204,000");
    assert!(has_khmer("ផែនការលក់ឆ្នាំ ២០២៦.xlsx"));
    assert!(!has_khmer("Catalog_2026.pdf"));
}

#[test]
fn rows_start_below_their_group_header() {
    let mut m = LauncherModel::default();
    m.set_query("a".into());
    m.apply(Message::KeywordResults {
        query: "a".into(),
        rows: vec![tests::row("x", 1), tests::row("y", 1)],
    });
    assert_eq!(m.headers(), vec!["Files", ""]);
    assert_eq!(m.row_top(0), HEADER_HEIGHT);
    assert_eq!(m.row_top(1), HEADER_HEIGHT + ROW_HEIGHT);
}

/// Compiles `ui/bar.slint` in the library's tests, so the bar's markup is checked without the
/// launcher binary.
#[cfg(test)]
mod bar_markup {
    slint::slint! {
        export { Bar, BarRow } from "../ui/bar.slint";
    }
    #[test]
    fn the_bar_markup_compiles() {
        let _ = std::any::type_name::<Bar>();
    }

    /// The bar's pick keys, as the box receives them: each press asks for one action, and a held
    /// key's auto-repeat asks for none, so holding Enter cannot pick twice.
    #[test]
    fn pick_keys_act_once_and_their_auto_repeat_does_nothing() {
        use slint::platform::{Key, WindowEvent};
        use slint::{ComponentHandle, SharedString};
        use std::{cell::RefCell, rc::Rc};
        i_slint_backend_testing::init_no_event_loop();
        let bar = Bar::new().unwrap();
        let actions = Rc::new(RefCell::new(Vec::<String>::new()));
        let seen = actions.clone();
        bar.on_action(move |a| seen.borrow_mut().push(a.to_string()));
        bar.show().unwrap();
        bar.invoke_caret_to(0);
        let window = bar.window();
        let send = |event| window.dispatch_event(event);
        let key = |text: SharedString| {
            send(WindowEvent::KeyPressed { text: text.clone() });
            send(WindowEvent::KeyPressRepeated { text: text.clone() });
            send(WindowEvent::KeyReleased { text });
        };
        let ctrl = |text: SharedString| {
            send(WindowEvent::KeyPressed { text: Key::Control.into() });
            key(text);
            send(WindowEvent::KeyReleased { text: Key::Control.into() });
        };
        key(Key::Return.into());
        ctrl(Key::Return.into());
        for n in 1..=9 {
            ctrl(n.to_string().into());
        }
        ctrl("g".into());
        let mut expected = vec!["pick".to_string(), "select".into()];
        expected.extend((1..=9).map(|n| n.to_string()));
        expected.push("quick".into());
        assert_eq!(*actions.borrow(), expected);
        // The arrows still repeat.
        actions.borrow_mut().clear();
        key(Key::DownArrow.into());
        assert_eq!(*actions.borrow(), vec!["down", "down"]);
    }
}

/// The first-run window's shortcut practice: Ctrl twice within 400 ms, with no other key between,
/// counts as learned.
#[cfg(test)]
mod welcome_markup {
    slint::slint! {
        export { Welcome, WelcomeStep, PlaceTile, PlaceKind } from "../ui/welcome.slint";
    }
    use slint::platform::{Key, WindowEvent};
    use slint::{ComponentHandle, SharedString};
    use std::time::Duration;

    fn practising() -> Welcome {
        i_slint_backend_testing::init_no_event_loop();
        let welcome = Welcome::new().unwrap();
        welcome.set_step(WelcomeStep::Indexing);
        welcome.show().unwrap();
        welcome
    }

    fn tap(welcome: &Welcome, key: SharedString) {
        welcome.window().dispatch_event(WindowEvent::KeyPressed { text: key.clone() });
        welcome.window().dispatch_event(WindowEvent::KeyReleased { text: key });
    }

    #[test]
    fn two_quick_ctrl_taps_learn_the_shortcut() {
        let welcome = practising();
        tap(&welcome, Key::Control.into());
        assert!(!welcome.get_learned());
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(200));
        tap(&welcome, Key::Control.into());
        assert!(welcome.get_learned());
    }

    #[test]
    fn slow_taps_or_another_key_between_do_not() {
        let welcome = practising();
        tap(&welcome, Key::Control.into());
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(600));
        tap(&welcome, Key::Control.into());
        assert!(!welcome.get_learned());
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(600));
        tap(&welcome, Key::Control.into());
        tap(&welcome, "a".into());
        tap(&welcome, Key::Control.into());
        assert!(!welcome.get_learned());
    }

    fn on_folders() -> Welcome {
        i_slint_backend_testing::init_no_event_loop();
        let welcome = Welcome::new().unwrap();
        welcome.set_places(slint::ModelRc::new(slint::VecModel::from(vec![PlaceTile {
            label: "Documents".into(),
            detail: "C:/Users/you/Documents".into(),
            kind: PlaceKind::Folder,
            checked: true,
        }])));
        welcome.set_any_picked(true);
        welcome.set_step(WelcomeStep::Folders);
        welcome.show().unwrap();
        welcome
    }

    #[test]
    fn tab_reaches_a_tile_and_space_toggles_it() {
        let welcome = on_folders();
        let toggled = std::rc::Rc::new(std::cell::Cell::new(None));
        let seen = toggled.clone();
        welcome.on_toggle_place(move |i| seen.set(Some(i)));
        tap(&welcome, Key::Tab.into());
        tap(&welcome, " ".into());
        assert_eq!(toggled.get(), Some(0));
    }

    #[test]
    fn a_tile_toggled_in_place_keeps_the_focus_for_the_next_tab() {
        use slint::Model;
        let welcome = on_folders();
        let tiles = std::rc::Rc::new(slint::VecModel::from(vec![
            PlaceTile { label: "Documents".into(), detail: "".into(), kind: PlaceKind::Folder, checked: true },
            PlaceTile { label: "Desktop".into(), detail: "".into(), kind: PlaceKind::Folder, checked: true },
        ]));
        welcome.set_places(tiles.clone().into());
        let toggled = std::rc::Rc::new(std::cell::RefCell::new(vec![]));
        let (seen, model) = (toggled.clone(), tiles.clone());
        // As welcome.rs does: flip the row in the same model.
        welcome.on_toggle_place(move |i| {
            let mut tile = model.row_data(i as usize).unwrap();
            tile.checked = !tile.checked;
            model.set_row_data(i as usize, tile);
            seen.borrow_mut().push(i);
        });
        tap(&welcome, Key::Tab.into());
        tap(&welcome, " ".into());
        tap(&welcome, Key::Tab.into());
        tap(&welcome, " ".into());
        assert_eq!(*toggled.borrow(), vec![0, 1]);
        assert!(!tiles.row_data(0).unwrap().checked && !tiles.row_data(1).unwrap().checked);
    }

    #[test]
    fn escape_puts_the_flow_away() {
        let welcome = on_folders();
        let dismissed = std::rc::Rc::new(std::cell::Cell::new(false));
        let seen = dismissed.clone();
        welcome.on_dismiss(move || seen.set(true));
        tap(&welcome, Key::Escape.into());
        assert!(dismissed.get());
    }
}

/// The update controls of `ui/options.slint` and `ui/launcher.slint`, and the launcher's offer of
/// meaning search for a query with no match, as main.rs drives them.
/// Slint's element queries need its debug info, so these run on request:
/// `SLINT_EMIT_DEBUG_INFO=1 cargo test -p kbach-search --lib update_markup -- --ignored`
#[cfg(test)]
mod update_markup {
    const _: Option<&str> = option_env!("SLINT_EMIT_DEBUG_INFO");

    slint::slint! {
        export { Options } from "../ui/options.slint";
        export { Launcher } from "../ui/launcher.slint";
    }
    use i_slint_backend_testing::ElementHandle;
    use slint::{platform::PointerEventButton, ComponentHandle};
    use std::{cell::RefCell, rc::Rc};

    fn shown(
        root: &impl i_slint_backend_testing::ElementRoot,
        label: &str,
    ) -> Option<ElementHandle> {
        ElementHandle::find_by_accessible_label(root, label).next()
    }

    fn click(root: &impl i_slint_backend_testing::ElementRoot, label: &str) {
        shown(root, label)
            .unwrap_or_else(|| panic!("no {label:?} shown"))
            .mock_single_click(PointerEventButton::Left);
    }

    #[test]
    #[ignore = "needs SLINT_EMIT_DEBUG_INFO=1 at build time"]
    fn the_about_page_shows_the_update_and_runs_its_buttons() {
        i_slint_backend_testing::init_no_event_loop();
        let options = Options::new().unwrap();
        let clicks = Rc::new(RefCell::new(Vec::new()));
        let seen = clicks.clone();
        options.on_update_action(move || seen.borrow_mut().push("update"));
        let seen = clicks.clone();
        options.on_open_update_page(move || seen.borrow_mut().push("page"));
        options.set_page(5);
        options.set_update_text("Version 0.2.0 is available.".into());
        options.set_update_button("Update and restart".into());
        options.set_update_primary(true);
        options.set_update_page("https://github.com/Caivy/kbach-search/releases/tag/v0.2.0".into());
        options.show().unwrap();
        assert!(shown(&options, "Version 0.2.0 is available.").is_some());
        click(&options, "Update and restart");
        click(&options, "What's new");
        assert_eq!(*clicks.borrow(), ["update", "page"]);

        options.set_update_text("Downloading version 0.2.0: 12 of 30 MB".into());
        options.set_update_button("".into());
        options.set_update_page("".into());
        assert!(shown(&options, "Downloading version 0.2.0: 12 of 30 MB").is_some());
        assert!(shown(&options, "Update and restart").is_none());
        assert!(shown(&options, "What's new").is_none());
    }

    #[test]
    #[ignore = "needs SLINT_EMIT_DEBUG_INFO=1 at build time"]
    fn the_launcher_footer_leads_to_a_waiting_update() {
        i_slint_backend_testing::init_no_event_loop();
        let launcher = Launcher::new().unwrap();
        let actions = Rc::new(RefCell::new(Vec::<String>::new()));
        let seen = actions.clone();
        launcher.on_action(move |a| seen.borrow_mut().push(a.to_string()));
        launcher.show().unwrap();
        assert!(shown(&launcher, "Version 0.2.0 available").is_none());
        launcher.set_update_note("Version 0.2.0 available".into());
        click(&launcher, "Version 0.2.0 available");
        assert_eq!(*actions.borrow(), ["update"]);
    }

    #[test]
    #[ignore = "needs SLINT_EMIT_DEBUG_INFO=1 at build time"]
    fn a_query_with_no_match_offers_meaning_search_while_it_is_off() {
        i_slint_backend_testing::init_no_event_loop();
        let launcher = Launcher::new().unwrap();
        let turned_on = Rc::new(RefCell::new(0));
        let seen = turned_on.clone();
        launcher.on_turn_on_meaning(move || *seen.borrow_mut() += 1);
        launcher.set_has_locations(true);
        launcher.set_query("journey".into());
        launcher.show().unwrap();
        assert!(shown(&launcher, "Nothing matches “journey”").is_some());
        click(&launcher, "Turn on meaning search");
        assert_eq!(*turned_on.borrow(), 1);
        launcher.set_meaning_on(true);
        assert!(shown(&launcher, "Turn on meaning search").is_none());
    }
}
