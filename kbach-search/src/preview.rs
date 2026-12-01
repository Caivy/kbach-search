//! What the preview pane shows for one result: the picture, the sheet around the matched row, or the
//! document around the matched paragraph. Loaded off the UI thread; plain data until it reaches Slint.
use kbach_core::extract::{self, Kind};
use kbach_core::textnorm::{norm, terms};
use kbach_core::{passage_location::PassageLocation, pdf};
use std::path::Path;

/// Rows or paragraphs shown before the match, so it appears near the top with some context.
const CONTEXT: usize = 4;
const MAX_ROWS: usize = 150;
const MAX_COLUMNS: usize = 26;
const MAX_BLOCKS: usize = 120;
/// Longest side of a decoded picture; larger images are scaled down before they reach the UI.
const MAX_IMAGE_SIDE: u32 = 1600;
/// PDF pages rendered per preview: the matched page, one before it and the rest after it.
pub const MAX_PDF_PAGES: usize = 5;
/// Pixel width PDF pages are rendered at (the pane is narrower; this stays sharp on scaled displays).
const PDF_WIDTH: u32 = 1100;
/// Pages whose text is read to find the first match when the result has no page location.
const PDF_SCAN_PAGES: usize = 300;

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
    /// Rendered PDF pages around the match, with the query's words marked on them.
    Pages {
        pages: Vec<pdf::PageImage>,
        /// Index into `pages` of the matched page.
        focus: usize,
        /// Pages in the whole document.
        total: usize,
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
    /// A label such as `Slide 3` rather than document text.
    pub heading: bool,
}

const IMAGES: &[&str] = &["jpg", "jpeg", "png", "gif", "bmp", "webp", "tif", "tiff"];
const SHEETS: &[&str] = &["xlsx", "xlsm", "xls"];

pub fn load(path: &Path, location: &PassageLocation, query: &str) -> Preview {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let result = if IMAGES.contains(&ext.as_str()) {
        image(path)
    } else if SHEETS.contains(&ext.as_str()) {
        sheet(path, location, query).or_else(|_| text(path, location, query))
    } else if ext == "pdf" && pdf::available() {
        pages(path, location, query)
    } else if ext == "pptx" {
        slides(path, location, query)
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

fn sheet(path: &Path, location: &PassageLocation, query: &str) -> anyhow::Result<Preview> {
    let grids = extract::sheet_grids(path)?;
    anyhow::ensure!(!grids.is_empty(), "This workbook has no sheets to show.");
    let words = terms(&norm(query));
    let wanted = match location {
        PassageLocation::Sheet { name, row } => Some((name.as_str(), *row)),
        _ => None,
    };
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
        .and_then(|(_, n)| n)
        .and_then(|n| grid.rows.iter().position(|(number, _)| *number == n))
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

fn pages(path: &Path, location: &PassageLocation, query: &str) -> anyhow::Result<Preview> {
    let doc = pdf::Document::open(path)?;
    let total = doc.page_count();
    anyhow::ensure!(total > 0, "This PDF has no pages.");
    let words = terms(&norm(query));
    let wanted = match location {
        PassageLocation::Page(page) => Some(*page),
        _ => None,
    }
    .filter(|n| (1..=total).contains(n))
    .or_else(|| {
        (1..=total.min(PDF_SCAN_PAGES))
            .find(|&n| doc.page_text(n).is_ok_and(|t| matches(&t, &words)))
    })
    .unwrap_or(1);
    let first = wanted.saturating_sub(1).max(1);
    let last = (first + MAX_PDF_PAGES - 1).min(total);
    let pages = (first..=last)
        .map(|n| doc.render(n, PDF_WIDTH, query))
        .collect::<anyhow::Result<Vec<_>>>()?;
    Ok(Preview::Pages {
        focus: wanted - first,
        pages,
        total,
    })
}

fn slides(path: &Path, location: &PassageLocation, query: &str) -> anyhow::Result<Preview> {
    let slides = extract::slide_paragraphs(path)?;
    anyhow::ensure!(
        slides.iter().any(|s| !s.is_empty()),
        "This presentation has no text to show."
    );
    let words = terms(&norm(query));
    let wanted = match location {
        PassageLocation::Slide(slide) => Some(*slide),
        _ => None,
    }
    .filter(|n| (1..=slides.len()).contains(n))
    .or_else(|| {
        slides
            .iter()
            .position(|s| s.iter().any(|p| matches(p, &words)))
            .map(|i| i + 1)
    })
    .unwrap_or(1);
    let mut blocks = Vec::new();
    for (i, paras) in slides.iter().enumerate().skip(wanted.saturating_sub(2)) {
        if blocks.len() >= MAX_BLOCKS {
            break;
        }
        blocks.push(Block {
            text: format!("Slide {}", i + 1),
            spans: Vec::new(),
            focus: i + 1 == wanted,
            heading: true,
        });
        blocks.extend(paras.iter().map(|p| Block {
            spans: kbach_core::locations::spans(p, query),
            text: p.clone(),
            focus: false,
            heading: false,
        }));
    }
    Ok(Preview::Text { blocks })
}

fn text(path: &Path, location: &PassageLocation, query: &str) -> anyhow::Result<Preview> {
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
        .position(|u| location.matches_unit(&u.loc))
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
                heading: false,
            })
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spreadsheet_columns_follow_excel_labels() {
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
        let Preview::Text { blocks } = load(&path, &PassageLocation::Unspecified, "officer") else {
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
        use kbach_core::{
            index::Index,
            search::{Opts, Rank, Searcher},
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("invoices.xlsx");
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../demo/corpus/vendor-invoices-2025.xlsx"),
            &path,
        )
        .unwrap();
        let mut index = Index::open(dir.path(), Some(&dir.path().join("index.sqlite"))).unwrap();
        index.scan(|_| {}).unwrap();
        let mut searcher = Searcher::open(index, Path::new("unused")).unwrap();
        let (hits, _) = searcher
            .search(
                "Phnom Penh",
                Opts {
                    meaning: false,
                    rank: Rank::Digup,
                    top: 1,
                    gate: 1.5,
                },
            )
            .unwrap();
        let location = hits[0].passage_location();
        let Preview::Sheet {
            tabs,
            active,
            columns,
            rows,
        } = load(&path, &location, "Phnom Penh")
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
        } = load(&path, &PassageLocation::Unspecified, "")
        else {
            panic!("expected image")
        };
        assert_eq!((width, height), (1600, 400));
        assert_eq!(rgba.len(), 1600 * 400 * 4);
    }

    #[test]
    fn unknown_types_explain_instead_of_failing() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["deck.ppt", "broken.pptx"] {
            let path = dir.path().join(name);
            std::fs::write(&path, b"x").unwrap();
            assert!(matches!(
                load(&path, &PassageLocation::Unspecified, "x"),
                Preview::Message(_)
            ));
        }
    }

    #[test]
    fn slide_preview_opens_at_the_matched_slide() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("deck.pptx");
        let slides: Vec<Vec<String>> = (1..=6)
            .map(|i| vec![format!("Slide title {i}"), format!("point {i}")])
            .collect();
        let mut slides: Vec<Vec<&str>> = slides
            .iter()
            .map(|s| s.iter().map(String::as_str).collect())
            .collect();
        slides[4].push("the valuation officer signed here");
        let slides: Vec<&[&str]> = slides.iter().map(Vec::as_slice).collect();
        kbach_core::fixtures::pptx(&path, &slides, &[]).unwrap();
        for location in ["slide 5", ""] {
            let Preview::Text { blocks } =
                load(&path, &PassageLocation::from_label(location), "officer")
            else {
                panic!("expected text")
            };
            let focus: Vec<&Block> = blocks.iter().filter(|b| b.focus).collect();
            assert_eq!(focus.len(), 1);
            assert!(focus[0].heading);
            assert_eq!(focus[0].text, "Slide 5");
            assert_eq!(blocks[0].text, "Slide 4", "one slide of context above");
            let hit = blocks.iter().find(|b| !b.spans.is_empty()).unwrap();
            assert_eq!(hit.text, "the valuation officer signed here");
        }
    }

    fn marked_pixels(page: &pdf::PageImage) -> usize {
        page.rgba
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[0] > 200 && p[1] > 150 && p[2] < 60)
            .count()
    }

    /// A PDF fixture, or `None` (and the test is skipped) when PDFium cannot be loaded.
    fn pdf_fixture(dir: &Path, pages: usize, matched: usize) -> Option<std::path::PathBuf> {
        if !pdf::available() {
            eprintln!("skipped: PDFium not found (set KBACH_PDFIUM)");
            return None;
        }
        let lines: Vec<Vec<String>> = (1..=pages)
            .map(|i| {
                let mut l = vec![format!("Report page {i}")];
                if i == matched {
                    l.push("The valuation officer signed here".into());
                }
                l
            })
            .collect();
        let lines: Vec<Vec<&str>> = lines
            .iter()
            .map(|l| l.iter().map(String::as_str).collect())
            .collect();
        let lines: Vec<&[&str]> = lines.iter().map(Vec::as_slice).collect();
        let path = dir.join("report.pdf");
        kbach_core::fixtures::pdf(&path, &lines).unwrap();
        Some(path)
    }

    #[test]
    fn pdf_preview_opens_at_the_matched_page_and_marks_the_words() {
        let dir = tempfile::tempdir().unwrap();
        let Some(path) = pdf_fixture(dir.path(), 9, 6) else {
            return;
        };
        for location in ["page 6", "page 6–7", ""] {
            let Preview::Pages {
                pages,
                focus,
                total,
            } = load(
                &path,
                &PassageLocation::from_label(location),
                "valuation officer",
            )
            else {
                panic!("expected pages")
            };
            assert_eq!(total, 9);
            let numbers: Vec<usize> = pages.iter().map(|p| p.number).collect();
            assert_eq!(numbers, [5, 6, 7, 8, 9]);
            assert_eq!(pages[focus].number, 6);
            assert!(pages[focus].hits > 0);
            assert!(marked_pixels(&pages[focus]) > 100);
            assert_eq!(marked_pixels(&pages[0]), 0);
        }
    }

    #[test]
    fn long_pdfs_render_only_a_few_bounded_pages() {
        let dir = tempfile::tempdir().unwrap();
        let Some(path) = pdf_fixture(dir.path(), 300, 290) else {
            return;
        };
        let started = std::time::Instant::now();
        let Preview::Pages { pages, total, .. } =
            load(&path, &PassageLocation::Unspecified, "officer")
        else {
            panic!("expected pages")
        };
        assert_eq!(total, 300);
        assert!(pages.len() <= MAX_PDF_PAGES);
        assert!(pages.iter().any(|p| p.number == 290 && p.hits > 0));
        for p in &pages {
            assert!(p.width.max(p.height) <= pdf::MAX_PAGE_SIDE);
            assert_eq!(p.rgba.len(), (p.width * p.height * 4) as usize);
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
    }
}
