//! Resident normalized filename table used for each keystroke.
use crate::textnorm::norm;
use rayon::prelude::*;
pub struct FilenameTable(pub Vec<String>);
impl FilenameTable {
    pub fn new(names: impl IntoIterator<Item = String>) -> Self {
        Self(names.into_iter().map(|s| norm(&s)).collect())
    }
    pub fn search(&self, query: &str) -> Vec<(usize, bool)> {
        let q = norm(query);
        if q.is_empty() {
            return Vec::new();
        }
        self.0
            .par_iter()
            .enumerate()
            .filter_map(|(i, n)| n.contains(&q).then(|| (i, n.starts_with(&q))))
            .collect()
    }
}
