//! Platform-independent launcher behavior.
pub mod preview;
use kbach_core::{embed::Device, scan::IndexStage};
use std::time::{Duration, Instant};
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: String,
    pub name: String,
    pub path: String,
    pub source: String,
    /// Where in the file the passage is, such as `sheet 'X' row 7`; empty for filename matches.
    pub location: String,
    pub passage: String,
    pub tier: u8,
    pub score: f32,
    pub name_spans: Vec<(usize, usize)>,
    pub passage_spans: Vec<(usize, usize)>,
}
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
}
impl Default for LauncherModel {
    fn default() -> Self {
        Self {
            query: String::new(),
            rows: vec![],
            selected: None,
            stage: IndexStage::Idle,
            device: Device::Cpu,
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
        self.rows.sort_by(|a, b| {
            b.tier
                .cmp(&a.tier)
                .then(b.score.total_cmp(&a.score))
                .then(a.id.cmp(&b.id))
        });
        self.rows.truncate(50);
        if !self
            .rows
            .iter()
            .any(|r| Some(&r.id) == self.selected.as_ref())
        {
            self.selected = self.rows.first().map(|r| r.id.clone());
        }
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
    pub fn shortcut(&self, number: usize) -> Option<&Row> {
        if (1..=5).contains(&number) {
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
    fn row(id: &str, tier: u8) -> Row {
        Row {
            id: id.into(),
            name: id.into(),
            path: id.into(),
            source: String::new(),
            location: String::new(),
            passage: String::new(),
            tier,
            name_spans: vec![],
            passage_spans: vec![],
            score: 0.0,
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
        assert!(m.shortcut(6).is_none());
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
            "<font color=\"#2347c5\">"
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
        "<font color=\"#2347c5\">ក</font>\\<"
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
