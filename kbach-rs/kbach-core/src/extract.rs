//! Per-format text extraction. Output is a list of sections, each a run of single-line units with a
//! location (`line 4`, `table 1 row 3`, `sheet 'X' row 7`, `page 2`). The chunker groups units of one
//! section into ~1,800-char passages and repeats the section head (sheet name + header row) in each.

use std::io::Read;
use std::path::Path;
use std::process::Command;

use anyhow::{anyhow, bail, Context, Result};
use calamine::{open_workbook_auto, Data, Reader};
use quick_xml::events::Event;

#[derive(Debug, Clone)]
pub struct Unit {
    pub loc: String,
    pub text: String,
}

#[derive(Debug, Default)]
pub struct Section {
    /// Repeated at the top of every passage cut from this section (xlsx: sheet name + header row).
    pub head: Option<Unit>,
    pub units: Vec<Unit>,
}

#[derive(Debug, Default)]
pub struct Extraction {
    pub sections: Vec<Section>,
    pub warnings: Vec<String>,
}

/// What the indexer does with a file, by extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    Docx,
    Sheet,
    Pdf,
    Slides,
    /// Legacy / unsupported office formats: findable by filename only.
    NameOnly,
}

pub fn kind_of(path: &Path) -> Option<Kind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "txt" | "md" => Kind::Text,
        "docx" => Kind::Docx,
        "xlsx" | "xlsm" | "xls" => Kind::Sheet,
        "pdf" => Kind::Pdf,
        "pptx" => Kind::Slides,
        "doc" | "ppt" | "rtf" | "odt" => Kind::NameOnly,
        _ => return None,
    })
}

pub fn extract(path: &Path, kind: Kind) -> Result<Extraction> {
    match kind {
        Kind::Text => text(path),
        Kind::Docx => docx(path),
        Kind::Sheet => sheet(path),
        Kind::Pdf => pdf(path),
        Kind::Slides => slides(path),
        Kind::NameOnly => bail!(
            "legacy format: indexed by filename only (save as .docx/.xlsx to search its text)"
        ),
    }
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn text(path: &Path) -> Result<Extraction> {
    let raw = std::fs::read(path)?;
    let mut ex = Extraction::default();
    let s = if raw.starts_with(&[0xff, 0xfe]) || raw.starts_with(&[0xfe, 0xff]) {
        let le = raw[0] == 0xff;
        let units: Vec<u16> = raw[2..]
            .chunks_exact(2)
            .map(|c| {
                if le {
                    u16::from_le_bytes([c[0], c[1]])
                } else {
                    u16::from_be_bytes([c[0], c[1]])
                }
            })
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        match String::from_utf8(raw) {
            Ok(s) => s,
            Err(e) => {
                ex.warnings
                    .push("not valid UTF-8; decoded with replacement characters".into());
                String::from_utf8_lossy(e.as_bytes()).into_owned()
            }
        }
    };
    let s = s.trim_start_matches('\u{feff}');
    // Units are lines (so a hit points at the matching CSV row or sentence); locations name the
    // blank-line-separated paragraph, as the Python MVP does.
    let mut sec = Section::default();
    let mut para = 0;
    let mut gap = true;
    for line in s.lines() {
        let t = one_line(line);
        if t.is_empty() {
            gap = true;
            continue;
        }
        if gap {
            para += 1;
            gap = false;
        }
        sec.units.push(Unit {
            loc: format!("paragraph {para}"),
            text: t,
        });
    }
    ex.sections.push(sec);
    Ok(ex)
}

fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// docx body paragraphs plus tables as `header: value | …` rows (merged cells read once).
fn docx(path: &Path) -> Result<Extraction> {
    let f = std::fs::File::open(path)?;
    let mut zip = zip::ZipArchive::new(f).context("not a valid .docx (zip) file")?;
    let mut xml = String::new();
    zip.by_name("word/document.xml")
        .context("word/document.xml missing")?
        .read_to_string(&mut xml)?;
    let mut rd = quick_xml::Reader::from_str(&xml);
    let mut ex = Extraction::default();
    let mut body = Section::default();
    let (mut pn, mut tn) = (0usize, 0usize);
    let mut tbl_depth = 0usize;
    let mut p_depth = 0usize;
    let mut in_t = false;
    let mut para = String::new();
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut cell = String::new();
    let mut vmerge_continue = false;
    loop {
        match rd
            .read_event()
            .map_err(|e| anyhow!("bad document.xml: {e}"))?
        {
            Event::Start(e) => match local(e.name().as_ref()) {
                "tbl" => {
                    tbl_depth += 1;
                    if tbl_depth == 1 {
                        rows.clear();
                    }
                }
                "tr" if tbl_depth == 1 => rows.push(Vec::new()),
                "tc" if tbl_depth == 1 => {
                    cell.clear();
                    vmerge_continue = false;
                }
                "p" => p_depth += 1,
                "t" => in_t = true,
                "vMerge" => {
                    vmerge_continue = !e.attributes().flatten().any(|a| &*a.value == "restart")
                }
                _ => {}
            },
            Event::Empty(e) => match local(e.name().as_ref()) {
                "ta" => para.push('\t'),
                "br" | "cr" => para.push(' '),
                "vMerge" if tbl_depth == 1 => {
                    vmerge_continue = !e.attributes().flatten().any(|a| &*a.value == "restart")
                }
                _ => {}
            },
            Event::Text(t) if in_t => para.push_str(&t.xml10_content()),
            Event::GeneralRef(r) if in_t => {
                if let Ok(Some(c)) = r.resolve_char_ref() {
                    para.push(c);
                } else {
                    let s = match &*r {
                        "amp" => "&",
                        "lt" => "<",
                        "gt" => ">",
                        "quot" => "\"",
                        "apos" => "'",
                        _ => "",
                    };
                    para.push_str(s);
                }
            }
            Event::End(e) => match local(e.name().as_ref()) {
                "t" => in_t = false,
                "p" => {
                    p_depth = p_depth.saturating_sub(1);
                    if p_depth > 0 {
                        para.push(' ');
                        continue;
                    }
                    let t = one_line(&para);
                    para.clear();
                    if t.is_empty() {
                        continue;
                    }
                    if tbl_depth > 0 {
                        if !cell.is_empty() {
                            cell.push(' ');
                        }
                        cell.push_str(&t);
                    } else {
                        pn += 1;
                        body.units.push(Unit {
                            loc: format!("paragraph {pn}"),
                            text: t,
                        });
                    }
                }
                "tc" if tbl_depth == 1 => {
                    let v = if vmerge_continue {
                        String::new()
                    } else {
                        cell.trim().to_string()
                    };
                    if let Some(r) = rows.last_mut() {
                        r.push(v);
                    }
                }
                "tbl" => {
                    tbl_depth -= 1;
                    if tbl_depth == 0 {
                        tn += 1;
                        if !body.units.is_empty() {
                            ex.sections.push(std::mem::take(&mut body));
                        }
                        ex.sections.push(table_section(tn, &rows));
                    }
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    if !body.units.is_empty() {
        ex.sections.push(body);
    }
    Ok(ex)
}

fn kv_row(header: &[String], vals: &[String]) -> String {
    vals.iter()
        .enumerate()
        .filter(|(_, v)| !v.is_empty())
        .map(|(i, v)| match header.get(i) {
            Some(h) if !h.is_empty() => format!("{h}: {v}"),
            _ => v.clone(),
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

fn table_section(tn: usize, rows: &[Vec<String>]) -> Section {
    let mut sec = Section::default();
    let Some(header) = rows.first() else {
        return sec;
    };
    if rows.len() == 1 {
        sec.units.push(Unit {
            loc: format!("table {tn} row 1"),
            text: header.join(" | "),
        });
    }
    for (i, r) in rows.iter().enumerate().skip(1) {
        let kv = kv_row(header, r);
        if !kv.is_empty() {
            sec.units.push(Unit {
                loc: format!("table {tn} row {}", i + 1),
                text: kv,
            });
        }
    }
    sec
}

fn cell(v: &Data) -> String {
    match v {
        Data::Empty | Data::Error(_) => String::new(),
        Data::String(s) => one_line(s),
        Data::Float(f) if f.fract() == 0.0 && f.abs() < 1e15 => format!("{}", *f as i64),
        Data::Float(f) => format!("{f}"),
        Data::Int(i) => i.to_string(),
        Data::Bool(b) => if *b { "True" } else { "False" }.into(),
        Data::DateTime(d) => match d.as_datetime() {
            Some(dt) if dt.time() == chrono::NaiveTime::MIN => dt.format("%Y-%m-%d").to_string(),
            Some(dt) => dt.format("%Y-%m-%d %H:%M:%S").to_string(),
            None => d.as_f64().to_string(),
        },
        Data::DateTimeIso(s) | Data::DurationIso(s) => s.clone(),
    }
}

/// One section per sheet. The header is the first row at least half as wide as the widest row (report
/// exports put title rows above it; those titles go into the head). Rows become `header: value | …`.
fn sheet_section(name: &str, rows: Vec<(usize, Vec<String>)>) -> Option<Section> {
    let rows: Vec<(usize, Vec<String>)> = rows
        .into_iter()
        .filter(|(_, r)| r.iter().any(|v| !v.is_empty()))
        .collect();
    let filled = |r: &Vec<String>| r.iter().filter(|v| !v.is_empty()).count();
    let widest = rows.iter().take(50).map(|(_, r)| filled(r)).max()?;
    let hi = rows
        .iter()
        .position(|(_, r)| filled(r) >= widest.div_ceil(2).max(2))
        .unwrap_or(0);
    let nonempty = |r: &Vec<String>| {
        r.iter()
            .filter(|v| !v.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join(" | ")
    };
    let mut head = vec![format!("Sheet: {name}")];
    head.extend(rows[..=hi].iter().map(|(_, r)| nonempty(r)));
    let mut sec = Section {
        head: Some(Unit {
            loc: format!("sheet '{name}' header"),
            text: head.join(" | "),
        }),
        units: Vec::new(),
    };
    let header = &rows[hi].1;
    for (idx, r) in &rows[hi + 1..] {
        sec.units.push(Unit {
            loc: format!("sheet '{name}' row {idx}"),
            text: kv_row(header, r),
        });
    }
    if sec.units.is_empty() {
        sec.units.push(sec.head.take().unwrap());
    }
    Some(sec)
}

/// One worksheet as displayed cells, for previews. Rows keep their spreadsheet row numbers.
pub struct SheetGrid {
    pub name: String,
    pub rows: Vec<(usize, Vec<String>)>,
}

/// Every worksheet of an `.xlsx`/`.xlsm`/`.xls` workbook as a cell grid.
pub fn sheet_grids(path: &Path) -> Result<Vec<SheetGrid>> {
    let mut wb = open_workbook_auto(path).map_err(|e| anyhow!("cannot open workbook: {e}"))?;
    let mut out = Vec::new();
    for name in wb.sheet_names().to_vec() {
        let Ok(range) = wb.worksheet_range(&name) else {
            continue;
        };
        let row0 = range.start().map(|(r, _)| r as usize).unwrap_or(0);
        let col0 = range.start().map(|(_, c)| c as usize).unwrap_or(0);
        let rows = range
            .rows()
            .enumerate()
            .map(|(i, r)| {
                let mut cells = vec![String::new(); col0];
                cells.extend(r.iter().map(cell));
                (row0 + i + 1, cells)
            })
            .collect();
        out.push(SheetGrid { name, rows });
    }
    Ok(out)
}

fn sheet(path: &Path) -> Result<Extraction> {
    let mut lead = [0u8; 64];
    let n = std::fs::File::open(path)?.read(&mut lead)?;
    let lead = String::from_utf8_lossy(&lead[..n]);
    let lead = lead.trim_start_matches('\u{feff}').trim_start();
    if lead.starts_with("<?xml") || lead.starts_with("<Workbook") {
        return spreadsheet_ml(path);
    }
    let mut wb = open_workbook_auto(path).map_err(|e| anyhow!("cannot open workbook: {e}"))?;
    let mut ex = Extraction::default();
    for name in wb.sheet_names().to_vec() {
        let range = match wb.worksheet_range(&name) {
            Ok(r) => r,
            Err(e) => {
                ex.warnings.push(format!("sheet '{name}': {e}"));
                continue;
            }
        };
        let row0 = range.start().map(|(r, _)| r as usize).unwrap_or(0);
        let rows = range
            .rows()
            .enumerate()
            .map(|(i, r)| (row0 + i + 1, r.iter().map(cell).collect()))
            .collect();
        ex.sections.extend(sheet_section(&name, rows));
    }
    Ok(ex)
}

/// Excel 2003 XML ("SpreadsheetML"), which report tools such as NetSuite export with a `.xls` name.
fn spreadsheet_ml(path: &Path) -> Result<Extraction> {
    let xml = std::fs::read_to_string(path).context("SpreadsheetML file is not UTF-8")?;
    let mut rd = quick_xml::Reader::from_str(&xml);
    let mut ex = Extraction::default();
    let attr = |e: &quick_xml::events::BytesStart, key: &str| -> Option<String> {
        e.attributes()
            .flatten()
            .find(|a| local(a.key.as_ref()) == key)
            .map(|a| a.value.to_string())
    };
    let (mut name, mut rows) = (String::new(), Vec::new());
    let (mut row, mut row_idx, mut col) = (Vec::<String>::new(), 0usize, 0usize);
    let (mut in_data, mut text, mut dtype, mut merge) =
        (false, String::new(), String::new(), 0usize);
    loop {
        match rd
            .read_event()
            .map_err(|e| anyhow!("bad SpreadsheetML: {e}"))?
        {
            Event::Empty(e) if local(e.name().as_ref()) == "Cell" => {
                if let Some(i) = attr(&e, "Index").and_then(|v| v.parse::<usize>().ok()) {
                    col = i.saturating_sub(1);
                }
                col += 1 + attr(&e, "MergeAcross")
                    .and_then(|v| v.parse::<usize>().ok())
                    .unwrap_or(0);
            }
            Event::Start(e)
                if matches!(
                    local(e.name().as_ref()),
                    "Worksheet" | "Row" | "Cell" | "Data"
                ) =>
            {
                match local(e.name().as_ref()) {
                    "Worksheet" => {
                        name = attr(&e, "Name")
                            .unwrap_or_else(|| format!("Sheet{}", ex.sections.len() + 1));
                        rows = Vec::new();
                        row_idx = 0;
                    }
                    "Row" => {
                        row_idx = attr(&e, "Index")
                            .and_then(|v| v.parse().ok())
                            .unwrap_or(row_idx + 1);
                        row = Vec::new();
                        col = 0;
                    }
                    "Cell" => {
                        if let Some(i) = attr(&e, "Index").and_then(|v| v.parse::<usize>().ok()) {
                            col = i.saturating_sub(1);
                        }
                        merge = attr(&e, "MergeAcross")
                            .and_then(|v| v.parse().ok())
                            .unwrap_or(0);
                        text.clear();
                    }
                    _ => {
                        in_data = true;
                        dtype = attr(&e, "Type").unwrap_or_default();
                    }
                }
            }
            Event::Text(t) if in_data => text.push_str(&t.xml10_content()),
            Event::GeneralRef(r) if in_data => {
                if let Ok(Some(c)) = r.resolve_char_ref() {
                    text.push(c);
                } else {
                    text.push_str(match &*r {
                        "amp" => "&",
                        "lt" => "<",
                        "gt" => ">",
                        "quot" => "\"",
                        "apos" => "'",
                        _ => "",
                    });
                }
            }
            Event::End(e) => match local(e.name().as_ref()) {
                "Data" => in_data = false,
                "Cell" => {
                    let mut v = one_line(&text);
                    if dtype == "DateTime" {
                        v = v
                            .trim_end_matches(".000")
                            .trim_end_matches("T00:00:00")
                            .replace('T', " ");
                    }
                    if row.len() <= col {
                        row.resize(col + 1, String::new());
                    }
                    row[col] = v;
                    col += 1 + merge;
                }
                "Row" => rows.push((row_idx, std::mem::take(&mut row))),
                "Worksheet" => ex
                    .sections
                    .extend(sheet_section(&name, std::mem::take(&mut rows))),
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(ex)
}

/// Resolves an XML entity or character reference inside text.
fn general_ref(r: &quick_xml::events::BytesRef) -> String {
    if let Ok(Some(c)) = r.resolve_char_ref() {
        return c.to_string();
    }
    match &**r {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        _ => "",
    }
    .to_string()
}

/// The slide XML files of a `.pptx`, in the order the deck shows them.
fn slide_names<R: Read + std::io::Seek>(zip: &mut zip::ZipArchive<R>) -> Result<Vec<String>> {
    let mut read = |name: &str| -> Option<String> {
        let mut s = String::new();
        zip.by_name(name).ok()?.read_to_string(&mut s).ok()?;
        Some(s)
    };
    let attr = |e: &quick_xml::events::BytesStart, key: &str| {
        e.attributes()
            .flatten()
            .find(|a| a.key.as_ref() == key)
            .map(|a| a.value.into_owned())
    };
    let mut ordered = Vec::new();
    if let (Some(pres), Some(rels)) = (
        read("ppt/presentation.xml"),
        read("ppt/_rels/presentation.xml.rels"),
    ) {
        let mut targets = std::collections::HashMap::new();
        let mut rd = quick_xml::Reader::from_str(&rels);
        while let Ok(ev) = rd.read_event() {
            match ev {
                Event::Empty(e) | Event::Start(e) if local(e.name().as_ref()) == "Relationship" => {
                    if let (Some(id), Some(t)) = (attr(&e, "Id"), attr(&e, "Target")) {
                        targets.insert(id, t);
                    }
                }
                Event::Eof => break,
                _ => {}
            }
        }
        let mut rd = quick_xml::Reader::from_str(&pres);
        while let Ok(ev) = rd.read_event() {
            match ev {
                Event::Empty(e) | Event::Start(e) if local(e.name().as_ref()) == "sldId" => {
                    if let Some(t) = attr(&e, "r:id").and_then(|id| targets.get(&id)) {
                        let t = t.trim_start_matches('/');
                        ordered.push(match t.strip_prefix("ppt/") {
                            Some(_) => t.to_string(),
                            None => format!("ppt/{t}"),
                        });
                    }
                }
                Event::Eof => break,
                _ => {}
            }
        }
    }
    ordered.retain(|n| zip.index_for_name(n).is_some());
    if ordered.is_empty() {
        let number = |n: &str| -> Option<usize> {
            n.strip_prefix("ppt/slides/slide")?
                .strip_suffix(".xml")?
                .parse()
                .ok()
        };
        let mut found: Vec<(usize, String)> = zip
            .file_names()
            .filter_map(|n| n.ok())
            .filter_map(|n| Some((number(&n)?, n.to_string())))
            .collect();
        found.sort();
        ordered = found.into_iter().map(|(_, n)| n).collect();
    }
    Ok(ordered)
}

/// The text paragraphs of every slide of a `.pptx`, in deck order (speaker notes are left out).
pub fn slide_paragraphs(path: &Path) -> Result<Vec<Vec<String>>> {
    let f = std::fs::File::open(path)?;
    let mut zip = zip::ZipArchive::new(f).context("not a valid .pptx (zip) file")?;
    let mut out = Vec::new();
    for name in slide_names(&mut zip)? {
        let mut xml = String::new();
        zip.by_name(&name)?.read_to_string(&mut xml)?;
        let mut rd = quick_xml::Reader::from_str(&xml);
        let (mut paras, mut para, mut in_t) = (Vec::new(), String::new(), false);
        loop {
            match rd.read_event().map_err(|e| anyhow!("bad {name}: {e}"))? {
                Event::Start(e) if local(e.name().as_ref()) == "t" => in_t = true,
                Event::Empty(e) if local(e.name().as_ref()) == "br" => para.push(' '),
                Event::Text(t) if in_t => para.push_str(&t.xml10_content()),
                Event::GeneralRef(r) if in_t => para.push_str(&general_ref(&r)),
                Event::End(e) => match local(e.name().as_ref()) {
                    "t" => in_t = false,
                    "p" => {
                        let t = one_line(&std::mem::take(&mut para));
                        if !t.is_empty() {
                            paras.push(t);
                        }
                    }
                    _ => {}
                },
                Event::Eof => break,
                _ => {}
            }
        }
        out.push(paras);
    }
    Ok(out)
}

/// `.pptx` slide text: one unit per paragraph, located `slide N`.
fn slides(path: &Path) -> Result<Extraction> {
    let mut sec = Section::default();
    for (i, paras) in slide_paragraphs(path)?.into_iter().enumerate() {
        sec.units.extend(paras.into_iter().map(|text| Unit {
            loc: format!("slide {}", i + 1),
            text,
        }));
    }
    let mut ex = Extraction::default();
    ex.sections.push(sec);
    Ok(ex)
}

/// PDF text, one unit per page: PDFium where it can be loaded, else poppler's `pdftotext`.
fn pdf(path: &Path) -> Result<Extraction> {
    if crate::pdf::available() {
        let doc = crate::pdf::Document::open(path)?;
        let pages = (1..=doc.page_count())
            .map(|n| doc.page_text(n))
            .collect::<Result<Vec<_>>>()?;
        return Ok(pdf_pages(pages.iter().map(String::as_str)));
    }
    if cfg!(windows) {
        bail!("PDFium (pdfium.dll) not found next to kbach-search.exe; indexed by filename only");
    }
    pdftotext(path)
}

/// Poppler's `pdftotext -layout` (pypdf-style extraction garbles shaped Khmer).
fn pdftotext(path: &Path) -> Result<Extraction> {
    let out = Command::new("pdftotext")
        .args(["-layout", "-enc", "UTF-8"])
        .arg(path)
        .arg("-")
        .output()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => {
                anyhow!("pdftotext (poppler) not installed; indexed by filename only")
            }
            _ => anyhow!("pdftotext failed to start: {e}"),
        })?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        if err.contains("assword") {
            bail!("password-protected PDF");
        }
        bail!(
            "pdftotext failed: {}",
            err.chars().take(200).collect::<String>().trim()
        );
    }
    let all = String::from_utf8_lossy(&out.stdout);
    let pages: Vec<&str> = all.split('\x0c').collect();
    let n = if pages.last().is_some_and(|p| p.trim().is_empty()) {
        pages.len() - 1
    } else {
        pages.len()
    };
    Ok(pdf_pages(pages[..n].iter().copied()))
}

fn pdf_pages<'a>(pages: impl Iterator<Item = &'a str>) -> Extraction {
    let mut ex = Extraction::default();
    let mut sec = Section::default();
    let mut empty = Vec::new();
    for (i, page) in pages.enumerate() {
        let t = one_line(page);
        if t.is_empty() {
            empty.push(i + 1);
            continue;
        }
        if t.chars().any(|c| (c as u32) < 32) {
            ex.warnings.push(format!(
                "page {}: control characters in extracted text (broken font encoding?)",
                i + 1
            ));
        }
        sec.units.push(Unit {
            loc: format!("page {}", i + 1),
            text: t,
        });
    }
    if !empty.is_empty() {
        ex.warnings.push(format!(
            "no extractable text on page(s) {empty:?} (scan? OCR is not included)"
        ));
    }
    ex.sections.push(sec);
    ex
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures;

    fn units(ex: &Extraction) -> Vec<(&str, &str)> {
        ex.sections
            .iter()
            .flat_map(|s| &s.units)
            .map(|u| (u.loc.as_str(), u.text.as_str()))
            .collect()
    }

    #[test]
    fn pptx_text_is_located_by_slide_in_the_order_the_deck_shows() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("deck.pptx");
        fixtures::pptx(
            &path,
            &[
                &["Budget review", "Road repairs cost $42,000"],
                &["Agenda", "Water & sanitation"],
            ],
            &[2, 1],
        )
        .unwrap();
        assert_eq!(kind_of(&path), Some(Kind::Slides));
        let ex = extract(&path, Kind::Slides).unwrap();
        assert_eq!(
            units(&ex),
            [
                ("slide 1", "Agenda"),
                ("slide 1", "Water & sanitation"),
                ("slide 2", "Budget review"),
                ("slide 2", "Road repairs cost $42,000"),
            ]
        );
        assert_eq!(kind_of(Path::new("old.ppt")), Some(Kind::NameOnly));
    }

    #[test]
    fn pdf_text_is_located_by_page() {
        if !crate::pdf::available() {
            eprintln!("skipped: PDFium not found (set KBACH_PDFIUM)");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("report.pdf");
        fixtures::pdf(
            &path,
            &[
                &["Road maintenance report"],
                &[],
                &["Total cost was $42,000"],
            ],
        )
        .unwrap();
        let ex = extract(&path, Kind::Pdf).unwrap();
        assert_eq!(
            units(&ex),
            [
                ("page 1", "Road maintenance report"),
                ("page 3", "Total cost was $42,000")
            ]
        );
        assert!(ex.warnings.iter().any(|w| w.contains("[2]")));
    }

    #[test]
    fn khmer_pdf_text_reads_each_syllable_once() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../demo/corpus/របាយការណ៍ទឹកស្អាត.pdf");
        let ex = extract(&path, Kind::Pdf).unwrap();
        let pages: Vec<String> = ex.sections[0]
            .units
            .iter()
            .map(|u| crate::textnorm::norm(&u.text))
            .collect();
        assert_eq!(
            pages,
            [
                "របាយការណ៍គម្រោងផ្គត់ផ្គង់ទឹកស្អាតដល់ភូមិ។គម្រោងនេះបានជីកអណ្តូងចំនួន១២កន្លែងដើម្បីឱ្យប្រជាជនមានទឹកស្អាតប្រើប្រាស់។",
                "ថវិកាសរុបសម្រាប់គម្រោងគឺ២៥,០០០ដុល្លារ។ការងារត្រូវបានបញ្ចប់នៅខែកញ្ញា។",
            ]
        );
    }
}
