//! Platform-independent launcher behavior.
use kbach_core::{embed::Device, scan::IndexStage};
use std::time::{Duration, Instant};
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: String,
    pub name: String,
    pub path: String,
    pub source: String,
    pub passage: String,
    pub tier: u8,
    pub score: f32,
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
    pub fn set_query(&mut self, query: String) {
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
            passage: String::new(),
            tier,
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
