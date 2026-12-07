//! Recently opened files and folders: kbach's own opens and Explorer bar picks, stored in
//! `history.json`, merged with live sources (Windows Recent, Downloads, Desktop) read on summon.
use kbach_core::config::RecentSources;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The most visits `history.json` keeps, newest first.
pub const LIMIT: usize = 500;
/// The fuzzy score a file name needs to count as a match: the "kinda matches" bar.
pub const MATCH: f32 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    File,
    Folder,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Origin {
    Kbach,
    WindowsRecent,
    Downloads,
    Desktop,
    ExplorerBar,
}

impl Origin {
    /// Only kbach's own opens and Explorer bar picks are written to `history.json`.
    pub fn stored(self) -> bool {
        matches!(self, Origin::Kbach | Origin::ExplorerBar)
    }

    pub fn enabled(self, sources: &RecentSources) -> bool {
        match self {
            Origin::Kbach | Origin::ExplorerBar => sources.kbach,
            Origin::WindowsRecent => sources.windows_recent,
            Origin::Downloads => sources.downloads,
            Origin::Desktop => sources.desktop,
        }
    }

    /// What happened, in plain words: "Opened 17h ago", "Downloaded 20h ago".
    pub fn describe(self, age: &str) -> String {
        match self {
            Origin::Kbach => format!("Opened in kbach {age}"),
            Origin::WindowsRecent => format!("Opened {age}"),
            Origin::Downloads => format!("Downloaded {age}"),
            Origin::Desktop => format!("On the Desktop, {age}"),
            Origin::ExplorerBar => format!("Picked in the Explorer bar {age}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Visit {
    pub path: PathBuf,
    pub kind: Kind,
    pub origin: Origin,
    /// Unix seconds.
    pub last: i64,
    pub count: u32,
}

/// A visit that matches what the person typed, best first.
#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    pub visit: Visit,
    /// Fuzzy score times frecency; frecency alone for the empty query.
    pub score: f32,
    /// Byte ranges of the file name that matched.
    pub spans: Vec<(usize, usize)>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct History {
    visits: Vec<Visit>,
    /// Paths removed from recent, and when: a live source only brings one back once it is newer.
    hidden: Vec<(PathBuf, i64)>,
    /// When the history was last cleared; older live entries stay hidden.
    cleared: i64,
    /// Read from Windows Recent, Downloads and Desktop on summon; never written.
    #[serde(skip)]
    live: Vec<Visit>,
}

impl History {
    /// `%APPDATA%\kbach-search\history.json`, beside the config.
    pub fn path() -> PathBuf {
        kbach_core::config::Config::path().with_file_name("history.json")
    }

    /// A missing or unreadable file is an empty history, so a bad write never stops the launcher.
    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let temp = path.with_extension("json.tmp");
        std::fs::write(&temp, serde_json::to_vec(self)?)?;
        std::fs::rename(temp, path)?;
        Ok(())
    }

    /// Upserts by path: `count += 1`, `last = now`. Keeps the newest `LIMIT`.
    pub fn record(&mut self, path: &Path, kind: Kind, origin: Origin, now: i64) {
        self.hidden.retain(|(p, _)| p != path);
        if let Some(visit) = self.visits.iter_mut().find(|v| v.path == path) {
            visit.count += 1;
            visit.last = now;
            visit.kind = kind;
            visit.origin = origin;
        } else {
            self.visits.push(Visit {
                path: path.to_path_buf(),
                kind,
                origin,
                last: now,
                count: 1,
            });
        }
        self.visits.sort_by(|a, b| b.last.cmp(&a.last));
        self.visits.truncate(LIMIT);
    }

    /// "Remove from recent": forgets the stored visit and hides live entries up to `now`.
    pub fn remove(&mut self, path: &Path, now: i64) {
        self.visits.retain(|v| v.path != path);
        self.live.retain(|v| v.path != path);
        self.hidden.retain(|(p, _)| p != path);
        self.hidden.push((path.to_path_buf(), now));
        if self.hidden.len() > LIMIT {
            self.hidden.remove(0);
        }
    }

    pub fn clear(&mut self, now: i64) {
        self.visits.clear();
        self.live.clear();
        self.hidden.clear();
        self.cleared = now;
    }

    /// Merges entries read from a live source: one per path, the newest.
    pub fn merge_live(&mut self, visits: impl IntoIterator<Item = Visit>) {
        for visit in visits {
            if visit.origin.stored() {
                continue;
            }
            if let Some(old) = self.live.iter_mut().find(|v| v.path == visit.path) {
                if visit.last >= old.last {
                    *old = visit;
                }
            } else {
                self.live.push(visit);
            }
        }
        self.live.sort_by(|a, b| b.last.cmp(&a.last));
        self.live.truncate(LIMIT);
    }

    /// Every known visit, one per path, newest first: a stored visit and a live one for the same
    /// path become the newer of the two, keeping the higher count.
    pub fn visits(&self) -> Vec<Visit> {
        let mut out: Vec<Visit> = self.visits.clone();
        for live in &self.live {
            if live.last <= self.cleared
                || self
                    .hidden
                    .iter()
                    .any(|(p, at)| p == &live.path && live.last <= *at)
            {
                continue;
            }
            if let Some(visit) = out.iter_mut().find(|v| v.path == live.path) {
                if live.last > visit.last {
                    visit.last = live.last;
                    visit.origin = live.origin;
                }
                visit.count = visit.count.max(live.count);
            } else {
                out.push(live.clone());
            }
        }
        out.sort_by(|a, b| b.last.cmp(&a.last).then(a.path.cmp(&b.path)));
        out
    }

    pub fn find(&self, path: &Path) -> Option<Visit> {
        self.visits().into_iter().find(|v| v.path == path)
    }

    /// Newest first, from enabled origins, for files and folders that still exist.
    pub fn recent(&self, sources: &RecentSources, limit: usize) -> Vec<Visit> {
        self.visits()
            .into_iter()
            .filter(|v| v.origin.enabled(sources))
            .filter(|v| v.path.exists())
            .take(limit)
            .collect()
    }

    /// What to suggest for `query`: the recent list for an empty query, otherwise the visits whose
    /// name kinda matches, by fuzzy score times frecency.
    pub fn suggest(
        &self,
        query: &str,
        sources: &RecentSources,
        now: i64,
        limit: usize,
    ) -> Vec<Suggestion> {
        if query.trim().is_empty() {
            return self
                .recent(sources, limit)
                .into_iter()
                .map(|visit| Suggestion {
                    score: frecency(&visit, now),
                    visit,
                    spans: vec![],
                })
                .collect();
        }
        let mut found: Vec<Suggestion> = self
            .visits()
            .into_iter()
            .filter(|v| v.origin.enabled(sources))
            .filter_map(|visit| {
                let name = file_name(&visit.path);
                let (score, spans) = fuzzy(query, &name)?;
                (score >= MATCH).then(|| Suggestion {
                    score: score * frecency(&visit, now),
                    visit,
                    spans,
                })
            })
            .collect();
        found.sort_by(|a, b| b.score.total_cmp(&a.score));
        // Existence is checked last, and only for what will be shown.
        found
            .into_iter()
            .filter(|s| s.visit.path.exists())
            .take(limit)
            .collect()
    }
}

pub fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

/// `(1 + ln count) * 0.5^(age_hours / 72)`: a visit loses half its weight every three days.
pub fn frecency(visit: &Visit, now: i64) -> f32 {
    let age_hours = (now - visit.last).max(0) as f32 / 3600.0;
    (1.0 + (visit.count.max(1) as f32).ln()) * 0.5f32.powf(age_hours / 72.0)
}

/// Case-insensitive subsequence match of `query` over a file name, with bonuses for a prefix, word
/// starts (after a space, `_`, `-`, `.`, or a lower-to-upper case change) and consecutive runs.
/// The score is 1.0 for the query typed as the start of the name. Spaces in the query are ignored.
pub fn fuzzy(query: &str, name: &str) -> Option<(f32, Vec<(usize, usize)>)> {
    const BASE: f32 = 1.0;
    const PREFIX: f32 = 2.0;
    const WORD: f32 = 1.5;
    const RUN: f32 = 1.5;
    let query: Vec<char> = query
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(fold)
        .collect();
    if query.is_empty() {
        return None;
    }
    let chars: Vec<(usize, char)> = name.char_indices().collect();
    let folded: Vec<char> = chars.iter().map(|&(_, c)| fold(c)).collect();
    let n = chars.len();
    let m = query.len();
    if m > n {
        return None;
    }
    let bonus = |j: usize| -> f32 {
        if j == 0 {
            return PREFIX;
        }
        let prev = chars[j - 1].1;
        let cur = chars[j].1;
        if matches!(prev, ' ' | '_' | '-' | '.' | '(' | '[')
            || (prev.is_lowercase() && cur.is_uppercase())
        {
            WORD
        } else {
            0.0
        }
    };
    // best[i][j]: best score matching query[..=i] with query[i] at name position j.
    const NONE: f32 = f32::NEG_INFINITY;
    let mut best = vec![vec![NONE; n]; m];
    let mut from = vec![vec![usize::MAX; n]; m];
    for j in 0..n {
        if folded[j] == query[0] {
            best[0][j] = BASE + bonus(j);
        }
    }
    for i in 1..m {
        // The best score for query[..i] ending strictly before j, and where it ended.
        let mut running = (NONE, usize::MAX);
        for j in i..n {
            if best[i - 1][j - 1] > running.0 {
                running = (best[i - 1][j - 1], j - 1);
            }
            if folded[j] != query[i] {
                continue;
            }
            let gap = running.0 + BASE + bonus(j);
            let run = if best[i - 1][j - 1] > NONE {
                best[i - 1][j - 1] + BASE + RUN.max(bonus(j))
            } else {
                NONE
            };
            if run >= gap && run > NONE {
                best[i][j] = run;
                from[i][j] = j - 1;
            } else if gap > NONE {
                best[i][j] = gap;
                from[i][j] = running.1;
            }
        }
    }
    let (mut j, score) = best[m - 1]
        .iter()
        .enumerate()
        .filter(|(_, s)| **s > NONE)
        // On a tie the earliest end wins, so "compass" marks the whole word in "Compass segment"
        // rather than "Compas" plus the word-start "s" of "segment".
        .max_by(|a, b| a.1.total_cmp(b.1).then(b.0.cmp(&a.0)))
        .map(|(j, s)| (j, *s))?;
    let mut positions = vec![0; m];
    for i in (0..m).rev() {
        positions[i] = j;
        j = from[i][j];
    }
    let ideal = BASE + PREFIX + (m - 1) as f32 * (BASE + RUN);
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for &p in &positions {
        let (start, c) = chars[p];
        let end = start + c.len_utf8();
        match spans.last_mut() {
            Some(last) if last.1 == start => last.1 = end,
            _ => spans.push((start, end)),
        }
    }
    Some(((score / ideal).min(1.0), spans))
}

fn fold(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// "just now", "5m ago", "17h ago", "3d ago", "2mo ago", "1y ago".
pub fn age(seconds: i64) -> String {
    let s = seconds.max(0);
    match s {
        s if s < 60 => "just now".into(),
        s if s < 3600 => format!("{}m ago", s / 60),
        s if s < 86_400 => format!("{}h ago", s / 3600),
        s if s < 30 * 86_400 => format!("{}d ago", s / 86_400),
        s if s < 365 * 86_400 => format!("{}mo ago", s / (30 * 86_400)),
        s => format!("{}y ago", s / (365 * 86_400)),
    }
}

/// The newest top-level entries of a folder such as Downloads, by when they arrived. Skips
/// shortcuts, `desktop.ini`, hidden dot files and downloads still in progress.
pub fn newest_entries(dir: &Path, origin: Origin, limit: usize) -> Vec<Visit> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return vec![];
    };
    let mut visits: Vec<Visit> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if name.starts_with('.')
                || name == "desktop.ini"
                || [".lnk", ".url", ".tmp", ".crdownload", ".part", ".partial"]
                    .iter()
                    .any(|ext| name.ends_with(ext))
            {
                return None;
            }
            let meta = entry.metadata().ok()?;
            let when = meta.created().or_else(|_| meta.modified()).ok()?;
            Some(Visit {
                path: entry.path(),
                kind: if meta.is_dir() {
                    Kind::Folder
                } else {
                    Kind::File
                },
                origin,
                last: unix(when),
                count: 1,
            })
        })
        .collect();
    visits.sort_by(|a, b| b.last.cmp(&a.last));
    visits.truncate(limit);
    visits
}

pub fn unix(time: std::time::SystemTime) -> i64 {
    time.duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

pub fn now() -> i64 {
    unix(std::time::SystemTime::now())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> RecentSources {
        RecentSources::default()
    }

    fn score(query: &str, name: &str) -> f32 {
        fuzzy(query, name).map_or(0.0, |(s, _)| s)
    }

    #[test]
    fn a_tie_marks_the_contiguous_letters_not_a_later_word_start() {
        let name = "Compass long filename segment.txt";
        assert_eq!(fuzzy("compass", name).unwrap().1, vec![(0, 7)]);
    }

    #[test]
    fn fuzzy_scores_prefixes_word_starts_and_runs_above_the_bar() {
        let catalog = "Catalog_2026_Christmas_Design.pdf";
        assert_eq!(score("cat", catalog), 1.0);
        assert!(score("design", catalog) > 0.9);
        assert!(score("ccd", catalog) >= 0.99, "initials of each word");
        assert!(score("CHRIST", catalog) > 0.9, "case does not matter");
        assert!(score("cat design", catalog) > 0.8, "query spaces are skipped");
        assert!(score("ctg", "Catalog.pdf") >= MATCH);
        assert!(score("aaa", "banana.txt") < MATCH, "scattered letters");
        assert!(score("ngp", "banana_report.txt") < MATCH);
        assert_eq!(fuzzy("xmas", catalog), None, "not a subsequence");
        assert_eq!(fuzzy("", catalog), None);
    }

    #[test]
    fn fuzzy_matches_khmer_names_on_both_sides_of_the_bar() {
        let plan = "ផែនការលក់ឆ្នាំ ២០២៦.xlsx";
        assert_eq!(score("ផែនការ", plan), 1.0);
        assert!(score("លក់", plan) >= MATCH);
        assert!(score("ឆ្នាំ", plan) >= MATCH);
        assert!(score("២០២៦", plan) >= MATCH, "after a space is a word start");
        assert!(score("នលឆ", plan) < MATCH, "scattered consonants");
        assert_eq!(fuzzy("សួស្តី", plan), None);
    }

    #[test]
    fn fuzzy_spans_cover_matched_characters_on_char_boundaries() {
        let (_, spans) = fuzzy("cd", "Catalog_Design.pdf").unwrap();
        assert_eq!(spans, vec![(0, 1), (8, 9)]);
        let plan = "ផែនការលក់";
        let (_, spans) = fuzzy("ការ", plan).unwrap();
        assert_eq!(spans.len(), 1);
        let (start, end) = spans[0];
        assert_eq!(&plan[start..end], "ការ");
    }

    #[test]
    fn frecency_halves_every_three_days_and_grows_with_visits() {
        let mut visit = Visit {
            path: "a".into(),
            kind: Kind::File,
            origin: Origin::Kbach,
            last: 0,
            count: 1,
        };
        assert_eq!(frecency(&visit, 0), 1.0);
        assert!((frecency(&visit, 72 * 3600) - 0.5).abs() < 1e-6);
        visit.count = 3;
        assert!((frecency(&visit, 0) - (1.0 + 3f32.ln())).abs() < 1e-6);
    }

    #[test]
    fn record_upserts_by_path_and_keeps_the_newest_500() {
        let mut history = History::default();
        history.record(Path::new("a"), Kind::File, Origin::Kbach, 10);
        history.record(Path::new("a"), Kind::File, Origin::Kbach, 20);
        assert_eq!(history.visits().len(), 1);
        assert_eq!(history.visits()[0].count, 2);
        assert_eq!(history.visits()[0].last, 20);
        for i in 0..600 {
            history.record(Path::new(&format!("f{i}")), Kind::File, Origin::Kbach, 100 + i);
        }
        let visits = history.visits();
        assert_eq!(visits.len(), LIMIT);
        assert_eq!(visits[0].path, Path::new("f599"));
    }

    #[test]
    fn recent_is_newest_first_from_enabled_sources_that_still_exist() {
        let dir = tempfile::tempdir().unwrap();
        let make = |name: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, "x").unwrap();
            path
        };
        let (a, b, d) = (make("a.txt"), make("b.txt"), make("d.txt"));
        let mut history = History::default();
        history.record(&a, Kind::File, Origin::Kbach, 10);
        history.record(&dir.path().join("gone.txt"), Kind::File, Origin::Kbach, 30);
        history.merge_live([
            Visit {
                path: b.clone(),
                kind: Kind::File,
                origin: Origin::Downloads,
                last: 20,
                count: 1,
            },
            Visit {
                path: d.clone(),
                kind: Kind::File,
                origin: Origin::WindowsRecent,
                last: 5,
                count: 1,
            },
        ]);
        let paths = |history: &History, sources: &RecentSources| -> Vec<PathBuf> {
            history
                .recent(sources, 10)
                .into_iter()
                .map(|v| v.path)
                .collect()
        };
        assert_eq!(paths(&history, &all()), vec![b.clone(), a.clone(), d.clone()]);
        let no_downloads = RecentSources {
            downloads: false,
            ..all()
        };
        assert_eq!(paths(&history, &no_downloads), vec![a.clone(), d.clone()]);
        history.remove(&b, 25);
        assert_eq!(paths(&history, &all()), vec![a.clone(), d.clone()]);
        history.clear(40);
        assert!(paths(&history, &all()).is_empty());
    }

    #[test]
    fn only_kbach_opens_and_bar_picks_are_saved() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("history.json");
        let mut history = History::default();
        history.record(Path::new("opened"), Kind::File, Origin::Kbach, 1);
        history.record(Path::new("picked"), Kind::Folder, Origin::ExplorerBar, 2);
        history.merge_live([Visit {
            path: "downloaded".into(),
            kind: Kind::File,
            origin: Origin::Downloads,
            last: 3,
            count: 1,
        }]);
        history.save(&file).unwrap();
        let loaded = History::load(&file);
        let mut saved: Vec<PathBuf> = loaded.visits().into_iter().map(|v| v.path).collect();
        saved.sort();
        assert_eq!(saved, vec![PathBuf::from("opened"), PathBuf::from("picked")]);
        assert!(History::load(&dir.path().join("missing.json"))
            .visits()
            .is_empty());
    }

    #[test]
    fn suggestions_rank_kinda_matching_names_by_score_times_frecency() {
        let dir = tempfile::tempdir().unwrap();
        let mut history = History::default();
        for (name, last) in [
            ("Catalog_Q4.pdf", 0),
            ("catalog old.pdf", 3600 * 24 * 30),
            ("banana.txt", 0),
        ] {
            let path = dir.path().join(name);
            std::fs::write(&path, "x").unwrap();
            history.record(&path, Kind::File, Origin::Kbach, last);
        }
        let now = 3600 * 24 * 30;
        let found = history.suggest("catalog", &all(), now, 10);
        let names: Vec<String> = found.iter().map(|s| file_name(&s.visit.path)).collect();
        assert_eq!(names, vec!["catalog old.pdf", "Catalog_Q4.pdf"]);
        assert!(found[0].score > found[1].score);
        assert_eq!(found[0].spans, vec![(0, 7)]);
        assert_eq!(history.suggest("", &all(), now, 2).len(), 2);
    }

    #[test]
    fn ages_and_origins_read_as_plain_verbs() {
        assert_eq!(age(30), "just now");
        assert_eq!(age(17 * 3600 + 5), "17h ago");
        assert_eq!(age(2 * 86_400), "2d ago");
        assert_eq!(Origin::WindowsRecent.describe("17h ago"), "Opened 17h ago");
        assert_eq!(Origin::Kbach.describe("2d ago"), "Opened in kbach 2d ago");
        assert_eq!(Origin::Downloads.describe("20h ago"), "Downloaded 20h ago");
        assert_eq!(Origin::Desktop.describe("3d ago"), "On the Desktop, 3d ago");
        assert_eq!(
            Origin::ExplorerBar.describe("1h ago"),
            "Picked in the Explorer bar 1h ago"
        );
    }

    #[test]
    fn newest_entries_skip_shortcuts_and_partial_downloads() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["a.pdf", "app.lnk", "big.zip.crdownload", "desktop.ini"] {
            std::fs::write(dir.path().join(name), "x").unwrap();
        }
        std::fs::create_dir(dir.path().join("Photos")).unwrap();
        let found = newest_entries(dir.path(), Origin::Downloads, 10);
        let mut names: Vec<String> = found.iter().map(|v| file_name(&v.path)).collect();
        names.sort();
        assert_eq!(names, vec!["Photos", "a.pdf"]);
        assert!(found
            .iter()
            .any(|v| v.kind == Kind::Folder && v.origin == Origin::Downloads));
    }
}
