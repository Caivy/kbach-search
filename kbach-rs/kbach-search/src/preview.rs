//! What the preview pane shows for one result: the picture, the sheet around the matched row, or the
//! document around the matched paragraph. Loaded off the UI thread; plain data until it reaches Slint.
use kbach_core::extract::{self, Kind};
use kbach_core::textnorm::{norm, terms};
use std::path::Path;

/// Rows or paragraphs shown before the match, so it appears near the top with some context.
const CONTEXT: usize = 4;
const MAX_ROWS: usize = 150;
const MAX_COLUMNS: usize = 26;
const MAX_BLOCKS: usize = 120;
/// Longest side of a decoded picture; larger images are scaled down before they reach the UI.
const MAX_IMAGE_SIDE: u32 = 1600;

#[derive(Debug)]
pub enum Preview {
    Image {
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    },
    Sheet {
        tabs: Vec<String>,
        active: usize,
        columns: Vec<String>,
        rows: Vec<GridRow>,
    },
    Text {
        blocks: Vec<Block>,
    },
    Message(String),
}

#[derive(Debug, PartialEq)]
pub struct GridRow {
    pub number: usize,
    pub focus: bool,
    pub cells: Vec<GridCell>,
}

#[derive(Debug, PartialEq)]
pub struct GridCell {
    pub text: String,
    pub hit: bool,
}

#[derive(Debug, PartialEq)]
pub struct Block {
    pub text: String,
    pub spans: Vec<(usize, usize)>,
    pub focus: bool,
}

const IMAGES: &[&str] = &["jpg", "jpeg", "png", "gif", "bmp", "webp", "tif", "tiff"];
const SHEETS: &[&str] = &["xlsx", "xlsm", "xls"];

/// `location` is the matched passage's place (`sheet 'X' row 7`, `paragraph 25`), empty for name matches.
pub fn load(path: &Path, location: &str, query: &str) -> Preview {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let result = if IMAGES.contains(&ext.as_str()) {
        image(path)
    } else if SHEETS.contains(&ext.as_str()) {
        sheet(path, location, query).or_else(|_| text(path, location, query))
    } else {
        text(path, location, query)
    };
    result.unwrap_or_else(|e| Preview::Message(e.to_string()))
}

fn image(path: &Path) -> anyhow::Result<Preview> {
    let mut picture = image::ImageReader::open(path)?
        .with_guessed_format()?
        .decode()?;
    if picture.width().max(picture.height()) > MAX_IMAGE_SIDE {
        picture = picture.resize(
            MAX_IMAGE_SIDE,
            MAX_IMAGE_SIDE,
            image::imageops::FilterType::Triangle,
        );
    }
    let rgba = picture.into_rgba8();
    Ok(Preview::Image {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
    })
}

fn matches(text: &str, words: &[String]) -> bool {
    let text = norm(text);
    !words.is_empty() && words.iter().any(|w| text.contains(w.as_str()))
}

/// `sheet 'Name' row 7` or `sheet 'Name' row 2–40` -> (`Name`, 7).
fn sheet_location(location: &str) -> Option<(&str, usize)> {
    let rest = location.strip_prefix("sheet '")?;
    let (name, rest) = rest.split_once("' row ")?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    Some((name, digits.parse().ok()?))
}

fn column_name(mut i: usize) -> String {
    let mut name = String::new();
    loop {
        name.insert(0, (b'A' + (i % 26) as u8) as char);
        if i < 26 {
            return name;
        }
        i = i / 26 - 1;
    }
}

fn sheet(path: &Path, location: &str, query: &str) -> anyhow::Result<Preview> {
    let grids = extract::sheet_grids(path)?;
    anyhow::ensure!(!grids.is_empty(), "This workbook has no sheets to show.");
    let words = terms(&norm(query));
    let wanted = sheet_location(location);
    let row_hits = |cells: &Vec<String>| cells.iter().any(|c| matches(c, &words));
    let active = wanted
        .and_then(|(name, _)| grids.iter().position(|g| g.name == name))
        .or_else(|| {
            grids
                .iter()
                .position(|g| g.rows.iter().any(|(_, r)| row_hits(r)))
        })
        .unwrap_or(0);
    let grid = &grids[active];
    let focus = wanted
        .filter(|(name, _)| *name == grid.name)
        .and_then(|(_, n)| grid.rows.iter().position(|(number, _)| *number == n))
        .or_else(|| grid.rows.iter().position(|(_, r)| row_hits(r)));
    let start = focus.map_or(0, |f| f.saturating_sub(CONTEXT));
    let shown = &grid.rows[start..grid.rows.len().min(start + MAX_ROWS)];
    let width = shown
        .iter()
        .filter_map(|(_, r)| r.iter().rposition(|c| !c.is_empty()))
        .max()
        .map_or(1, |last| last + 1)
        .min(MAX_COLUMNS);
    Ok(Preview::Sheet {
        tabs: grids.iter().map(|g| g.name.clone()).collect(),
        active,
        columns: (0..width).map(column_name).collect(),
        rows: shown
            .iter()
            .enumerate()
            .map(|(i, (number, cells))| GridRow {
                number: *number,
                focus: focus == Some(start + i),
                cells: (0..width)
                    .map(|c| {
                        let text = cells.get(c).cloned().unwrap_or_default();
                        GridCell {
                            hit: matches(&text, &words),
                            text,
                        }
                    })
                    .collect(),
            })
            .collect(),
    })
}

fn text(path: &Path, location: &str, query: &str) -> anyhow::Result<Preview> {
    let kind = extract::kind_of(path)
        .filter(|k| *k != Kind::NameOnly)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "There is no preview for this kind of file yet. Press Enter to open it."
            )
        })?;
    let extraction = extract::extract(path, kind)?;
    let units: Vec<_> = extraction
        .sections
        .iter()
        .flat_map(|s| s.head.iter().chain(&s.units))
        .collect();
    anyhow::ensure!(!units.is_empty(), "This file has no text to show.");
    let words = terms(&norm(query));
    let focus = units
        .iter()
        .position(|u| !location.is_empty() && u.loc == location)
        .or_else(|| units.iter().position(|u| matches(&u.text, &words)));
    let start = focus.map_or(0, |f| f.saturating_sub(CONTEXT));
    Ok(Preview::Text {
        blocks: units[start..units.len().min(start + MAX_BLOCKS)]
            .iter()
            .enumerate()
            .map(|(i, u)| Block {
                spans: kbach_core::locations::spans(&u.text, query),
                focus: focus == Some(start + i),
                text: u.text.clone(),
            })
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locations_name_the_sheet_and_first_row() {
        assert_eq!(sheet_location("sheet 'Staff' row 7"), Some(("Staff", 7)));
        assert_eq!(
            sheet_location("sheet 'ខែមករា' row 2–40"),
            Some(("ខែមករា", 2))
        );
        assert_eq!(sheet_location("paragraph 3"), None);
        assert_eq!(column_name(0), "A");
        assert_eq!(column_name(25), "Z");
        assert_eq!(column_name(26), "AA");
    }

    #[test]
    fn text_preview_starts_just_before_the_matched_paragraph() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.txt");
        let lines: Vec<String> = (1..=30).map(|i| format!("line number {i}")).collect();
        let mut text = lines.join("\n\n");
        text.push_str("\n\nthe valuation officer signed here");
        std::fs::write(&path, text).unwrap();
        let Preview::Text { blocks } = load(&path, "", "officer") else {
            panic!("expected text")
        };
        let focus = blocks.iter().position(|b| b.focus).unwrap();
        assert_eq!(focus, CONTEXT);
        assert_eq!(blocks[focus].text, "the valuation officer signed here");
        assert_eq!(&blocks[focus].text[14..21], "officer");
        assert_eq!(blocks[focus].spans, vec![(14, 21)]);
    }

    #[test]
    fn sheet_preview_opens_the_matched_sheet_at_the_matched_row() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../demo/corpus/vendor-invoices-2025.xlsx");
        let Preview::Sheet {
            tabs,
            active,
            columns,
            rows,
        } = load(&path, "sheet 'Invoices' row 3", "Phnom Penh")
        else {
            panic!("expected sheet")
        };
        assert_eq!(tabs[active], "Invoices");
        assert_eq!(columns, ["A", "B", "C", "D"]);
        let focus = rows.iter().find(|r| r.focus).unwrap();
        assert_eq!(focus.number, 3);
        let hits: Vec<&str> = focus
            .cells
            .iter()
            .filter(|c| c.hit)
            .map(|c| c.text.as_str())
            .collect();
        assert_eq!(hits, ["Phnom Penh Print"]);
    }

    #[test]
    fn pictures_are_scaled_to_fit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("poster.png");
        image::RgbaImage::new(3200, 800).save(&path).unwrap();
        let Preview::Image {
            width,
            height,
            rgba,
        } = load(&path, "", "")
        else {
            panic!("expected image")
        };
        assert_eq!((width, height), (1600, 400));
        assert_eq!(rgba.len(), 1600 * 400 * 4);
    }

    #[test]
    fn unknown_types_explain_instead_of_failing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("deck.pptx");
        std::fs::write(&path, b"x").unwrap();
        assert!(matches!(load(&path, "", "x"), Preview::Message(_)));
    }
}
