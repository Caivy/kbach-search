//! Platform-independent launcher behavior.
pub mod preview;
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
}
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

/// Launcher list geometry, shared with `ui/launcher.slint`.
pub const ROW_HEIGHT: f32 = 52.0;
pub const HEADER_HEIGHT: f32 = 30.0;

pub enum Message {
    KeywordResults { query: String, rows: Vec<Row> },
    MeaningResults { query: String, rows: Vec<Row> },
}
pub struct LauncherModel {
    pub query: String,
    pub rows: Vec<Row>,
    pub selected: Option<String>,
    pub stage: IndexStage,
    pub device: Device,
    preview: PreviewSelection,
}
impl Default for LauncherModel {
    fn default() -> Self {
        Self {
            query: String::new(),
            rows: vec![],
            selected: None,
            stage: IndexStage::Idle,
            device: Device::Cpu,
            preview: PreviewSelection::default(),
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
        self.selected = None;
        self.preview.clear();
    }

    pub fn preview_request(&mut self, sheet_tab: Option<String>) -> Option<PreviewRequest> {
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
    pub fn apply(&mut self, message: Message) {
        let (query, rows, merge) = match message {
            Message::KeywordResults { query, rows } => (query, rows, false),
            Message::MeaningResults { query, rows } => (query, rows, true),
        };
        if query != self.query {
            return;
        }
        if !merge {
            self.rows.clear();
        }
        for row in rows {
            if let Some(old) = self.rows.iter_mut().find(|r| r.id == row.id) {
                *old = row;
            } else {
                self.rows.push(row);
            }
        }
        self.rows
            .sort_by(|a, b| a.rank.compare(&b.rank).then(a.id.cmp(&b.id)));
        self.rows.truncate(50);
        if !self
            .rows
            .iter()
            .any(|r| Some(&r.id) == self.selected.as_ref())
        {
            self.selected = self.rows.first().map(|r| r.id.clone());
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
        self.rows
            .iter()
            .map(|_| {
                let group = "Files";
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
        let i = self
            .rows
            .iter()
            .position(|r| Some(&r.id) == self.selected.as_ref())
            .unwrap_or(0);
        self.selected = Some(
            self.rows[(i as isize + delta).clamp(0, self.rows.len() as isize - 1) as usize]
                .id
                .clone(),
        );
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
#[derive(Clone, Copy)]
pub enum KeyEvent {
    CtrlDown,
    CtrlUp,
    Other,
}
#[derive(Default)]
enum SummonState {
    #[default]
    Idle,
    Down,
    Released(Instant),
}
#[derive(Default)]
pub struct SummonDetector {
    state: SummonState,
}
impl SummonDetector {
    pub fn on_key(&mut self, event: KeyEvent, now: Instant) -> bool {
        let fire = matches!((&self.state,event), (SummonState::Released(t),KeyEvent::CtrlDown) if now.saturating_duration_since(*t) <= Duration::from_millis(350));
        self.state = match (&self.state, event) {
            (_, KeyEvent::Other) => SummonState::Idle,
            (SummonState::Idle, KeyEvent::CtrlDown) => SummonState::Down,
            (SummonState::Down, KeyEvent::CtrlUp) => SummonState::Released(now),
            (SummonState::Released(_), KeyEvent::CtrlDown) if !fire => SummonState::Down,
            _ => SummonState::Idle,
        };
        fire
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
        }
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

    #[test]
    fn summon_requires_release_and_no_intervening_key() {
        let t = Instant::now();
        let mut d = SummonDetector::default();
        assert!(!d.on_key(KeyEvent::CtrlDown, t));
        assert!(!d.on_key(KeyEvent::CtrlUp, t));
        assert!(d.on_key(KeyEvent::CtrlDown, t + Duration::from_millis(350)));
        for sequence in [
            vec![
                KeyEvent::CtrlDown,
                KeyEvent::CtrlDown,
                KeyEvent::CtrlUp,
                KeyEvent::CtrlDown,
            ],
            vec![
                KeyEvent::CtrlDown,
                KeyEvent::CtrlUp,
                KeyEvent::Other,
                KeyEvent::CtrlDown,
            ],
        ] {
            let mut d = SummonDetector::default();
            for e in sequence {
                assert!(!d.on_key(e, t));
            }
        }
        let mut d = SummonDetector::default();
        d.on_key(KeyEvent::CtrlDown, t);
        d.on_key(KeyEvent::CtrlUp, t);
        assert!(!d.on_key(KeyEvent::CtrlDown, t + Duration::from_millis(351)));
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

/// Convert validated UTF-8 evidence spans to Slint's coloured Markdown text.
pub fn highlight(text: &str, spans: &[(usize, usize)], dark: bool) -> String {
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
        result.push_str(if dark {
            "<font color=\"#93a9ff\">"
        } else {
            "<font color=\"#1a6ef5\">"
        });
        result.push_str(&escape(&text[start..end]));
        result.push_str("</font>");
        cursor = end;
    }
    result.push_str(&escape(&text[cursor..]));
    result
}
#[test]
fn highlighting_preserves_khmer_boundaries_and_escapes_markup() {
    assert_eq!(
        highlight("ក<", &[(0, 3), (1, 2)], false),
        "<font color=\"#1a6ef5\">ក</font>\\<"
    );
}

/// Normalize Windows verbatim paths for presentation only.
pub fn display_path(path: &str) -> String {
    if let Some(unc) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else {
        path.strip_prefix(r"\\?\").unwrap_or(path).to_owned()
    }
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

/// `D:\Samnang\Project\Catalog` -> `D:\Samn...ject\Catalog`: Listary's middle ellipsis, keeping
/// more of the end, which names the folder.
pub fn elide_middle(text: &str, max: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max || max < 5 {
        return text.to_owned();
    }
    let keep = max - 3;
    let head = keep * 2 / 5;
    let tail = keep - head;
    let mut out: String = chars[..head].iter().collect();
    out.push_str("...");
    out.extend(&chars[chars.len() - tail..]);
    out
}

#[test]
fn elide_middle_keeps_both_ends_of_a_folder() {
    assert_eq!(elide_middle(r"C:\Users\Admin", 40), r"C:\Users\Admin");
    let out = elide_middle(r"D:\Samnang\Project\Khmer New Year\Catalog", 24);
    assert_eq!(out.chars().count(), 24);
    assert!(out.starts_with(r"D:\Sam") && out.ends_with(r"Year\Catalog") && out.contains("..."));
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
