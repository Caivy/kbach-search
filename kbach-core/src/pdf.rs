//! PDF text and page pictures through PDFium, loaded at run time (`pdfium.dll` next to the program on
//! Windows, `libpdfium.so` on Linux). `KBACH_PDFIUM` names the library file or its folder explicitly.
use anyhow::{anyhow, Context, Result};
use pdfium_render::prelude::*;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Longest side of a rendered page, in pixels, whatever width is asked for.
pub const MAX_PAGE_SIDE: u32 = 2000;
const HIGHLIGHT: [u8; 3] = [255, 214, 0];
/// Stands for a space PDFium generated, until the page text is assembled.
const GAP: char = '\u{1}';

fn candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(p) = std::env::var_os("KBACH_PDFIUM").map(PathBuf::from) {
        out.push(if p.is_dir() {
            Pdfium::pdfium_platform_library_name_at_path(&p)
        } else {
            p
        });
    }
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
    {
        out.push(Pdfium::pdfium_platform_library_name_at_path(&dir));
    }
    out
}

fn bind() -> Result<Pdfium, String> {
    let mut errors = Vec::new();
    for path in candidates().into_iter().filter(|p| p.is_file()) {
        match Pdfium::bind_to_library(&path) {
            Ok(b) => return Ok(Pdfium::new(b)),
            Err(e) => errors.push(format!("{}: {e}", path.display())),
        }
    }
    match Pdfium::bind_to_system_library() {
        Ok(b) => Ok(Pdfium::new(b)),
        Err(e) => {
            errors.push(format!("system library: {e}"));
            Err(errors.join("; "))
        }
    }
}

pub(crate) fn pdfium() -> Result<&'static Pdfium> {
    static PDFIUM: OnceLock<Result<Pdfium, String>> = OnceLock::new();
    PDFIUM
        .get_or_init(bind)
        .as_ref()
        .map_err(|e| anyhow!("PDFium is not available ({e})"))
}

/// Whether PDFium could be loaded in this process.
pub fn available() -> bool {
    pdfium().is_ok()
}

/// One rendered page with the query's matches painted over it.
#[derive(Debug)]
pub struct PageImage {
    /// 1-based.
    pub number: usize,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// How many places on the page match the query.
    pub hits: usize,
}

pub struct Document {
    doc: PdfDocument<'static>,
}

fn opened(e: PdfiumError) -> anyhow::Error {
    match e {
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => {
            anyhow!("password-protected PDF")
        }
        e => anyhow!("cannot open PDF: {e}"),
    }
}

impl Document {
    pub fn open(path: &Path) -> Result<Self> {
        let doc = pdfium()?.load_pdf_from_file(path, None).map_err(opened)?;
        Ok(Self { doc })
    }

    pub fn page_count(&self) -> usize {
        self.doc.pages().len() as usize
    }

    fn page(&self, number: usize) -> Result<PdfPage<'static>> {
        anyhow::ensure!(
            (1..=self.page_count()).contains(&number),
            "page {number} is not in this PDF"
        );
        self.doc
            .pages()
            .get((number - 1) as PdfPageIndex)
            .map_err(|e| anyhow!("page {number}: {e}"))
    }

    /// The page's text in content order. Glyph runs drawn twice over the same place are read once:
    /// PDF writers map each glyph of a shaped Khmer cluster back to the whole cluster, and fake bold
    /// draws a run twice, so PDFium alone would repeat syllables (poppler drops these too).
    pub fn page_text(&self, number: usize) -> Result<String> {
        let page = self.page(number)?;
        let text = page.text().with_context(|| format!("page {number} text"))?;
        let mut glyphs: Vec<Glyph> = Vec::new();
        for c in text.chars().iter() {
            let Some(ch) = c.unicode_char() else { continue };
            if matches!(ch, '\u{2}' | '\u{fffe}' | '\u{ffff}' | '\0') {
                continue;
            }
            let generated = c.is_generated().unwrap_or(false);
            let origin = c
                .origin()
                .map(|(x, y)| (x.value, y.value))
                .unwrap_or_default();
            let (left, right) = c
                .loose_bounds()
                .map(|b| (b.left().value, b.right().value))
                .unwrap_or((origin.0, origin.0));
            match glyphs.last_mut() {
                Some(g) if !generated && !g.generated && g.origin == origin => {
                    g.text.push(ch);
                    g.left = g.left.min(left);
                    g.right = g.right.max(right);
                }
                _ => glyphs.push(Glyph {
                    text: ch.to_string(),
                    origin,
                    left,
                    right,
                    generated,
                }),
            }
        }
        let mut out = String::new();
        let mut kept: Vec<usize> = Vec::new();
        let mut dropped_last = false;
        for (i, g) in glyphs.iter().enumerate() {
            if g.generated {
                if !dropped_last {
                    out.push(GAP);
                }
                continue;
            }
            // A repeat runs backwards over the line instead of advancing, and repeats a glyph
            // just drawn on the same baseline.
            let backwards = kept.last().is_some_and(|&k| g.left < glyphs[k].right - 0.5);
            let repeat = backwards
                && kept.iter().rev().take(4).any(|&k| {
                    glyphs[k].text == g.text && (glyphs[k].origin.1 - g.origin.1).abs() < 3.0
                });
            dropped_last = repeat;
            if !repeat {
                out.push_str(&g.text);
                kept.push(i);
            }
        }
        // PDFium adds a space wherever glyphs leave a gap. Between two Khmer characters that is a
        // drawn subscript or vowel, not a word break, so it is dropped.
        let chars: Vec<char> = out.chars().collect();
        let khmer = |c: Option<&char>| c.is_some_and(|c| crate::textnorm::is_khmer(*c));
        let out = chars
            .iter()
            .enumerate()
            .filter_map(|(i, &c)| {
                if c != GAP {
                    return Some(c);
                }
                let prev = chars[..i].iter().rev().find(|&&c| c != GAP);
                let next = chars[i + 1..].iter().find(|&&c| c != GAP);
                (!(khmer(prev) && khmer(next))).then_some(' ')
            })
            .collect();
        Ok(out)
    }

    /// Renders a page `width` pixels wide (capped at [`MAX_PAGE_SIDE`]) and highlights every place
    /// PDFium's text search finds the whole query or one of its words.
    pub fn render(&self, number: usize, width: u32, query: &str) -> Result<PageImage> {
        let page = self.page(number)?;
        let (pw, ph) = (page.width().value.max(1.0), page.height().value.max(1.0));
        let mut scale = width.min(MAX_PAGE_SIDE) as f32 / pw;
        if ph * scale > MAX_PAGE_SIDE as f32 {
            scale = MAX_PAGE_SIDE as f32 / ph;
        }
        let (w, h) = (
            ((pw * scale).round() as i32).max(1),
            ((ph * scale).round() as i32).max(1),
        );
        let bitmap = page
            .render_with_config(
                &PdfRenderConfig::new()
                    .set_target_size(w, h)
                    .render_form_data(true)
                    .render_annotations(true),
            )
            .map_err(|e| anyhow!("page {number}: {e}"))?;
        let (w, h) = (bitmap.width() as u32, bitmap.height() as u32);
        let mut rgba = bitmap.as_rgba_bytes();
        let mut boxes = Vec::new();
        if let Ok(text) = page.text() {
            for word in needles(query) {
                let Ok(search) = text.search(&word, &PdfSearchOptions::new()) else {
                    continue;
                };
                while let Some(found) = search.find_next() {
                    boxes.extend(found.iter().map(|s| s.bounds()));
                }
            }
        }
        let mut marked = vec![false; (w * h) as usize];
        let hits = boxes.len();
        for b in boxes {
            let px = |v: f32, max: u32| ((v * scale).round().max(0.0) as u32).min(max);
            let (x0, x1) = (px(b.left().value, w), px(b.right().value, w));
            let (y0, y1) = (px(ph - b.top().value, h), px(ph - b.bottom().value, h));
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = (y * w + x) as usize;
                    if std::mem::replace(&mut marked[i], true) {
                        continue;
                    }
                    // Multiply, so dark text stays readable over the mark.
                    for c in 0..3 {
                        let v = rgba[i * 4 + c] as u16 * HIGHLIGHT[c] as u16 / 255;
                        rgba[i * 4 + c] = v as u8;
                    }
                }
            }
        }
        Ok(PageImage {
            number,
            width: w,
            height: h,
            rgba,
            hits,
        })
    }
}

/// The whole query, then each of its words, longest first and without repeats.
fn needles(query: &str) -> Vec<String> {
    let mut words: Vec<String> = std::iter::once(query.trim())
        .chain(query.split_whitespace())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect();
    words.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    words.dedup();
    words
}

/// Characters PDFium places at one origin: one drawn glyph and the text it maps to.
struct Glyph {
    text: String,
    origin: (f32, f32),
    left: f32,
    right: f32,
    generated: bool,
}
