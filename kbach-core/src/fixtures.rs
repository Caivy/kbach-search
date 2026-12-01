//! Small documents built on the fly for tests, so no binary fixtures are committed.
use anyhow::{anyhow, Result};
use std::io::Write;
use std::path::Path;

/// A `.pptx` whose slides hold the given paragraphs. `order` lists slide file numbers in the order
/// the deck shows them (`[2, 1]` shows `slide2.xml` first); empty means file order.
pub fn pptx(path: &Path, slides: &[&[&str]], order: &[usize]) -> Result<()> {
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path)?);
    let opts = zip::write::SimpleFileOptions::default();
    let order: Vec<usize> = if order.is_empty() {
        (1..=slides.len()).collect()
    } else {
        order.to_vec()
    };
    let ids: String = order
        .iter()
        .enumerate()
        .map(|(i, n)| format!(r#"<p:sldId id="{}" r:id="rId{n}"/>"#, 256 + i))
        .collect();
    zip.start_file("ppt/presentation.xml", opts)?;
    write!(
        zip,
        r#"<?xml version="1.0" encoding="UTF-8"?><p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldIdLst>{ids}</p:sldIdLst></p:presentation>"#
    )?;
    let rels: String = (1..=slides.len())
        .map(|n| format!(r#"<Relationship Id="rId{n}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide{n}.xml"/>"#))
        .collect();
    zip.start_file("ppt/_rels/presentation.xml.rels", opts)?;
    write!(
        zip,
        r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{rels}</Relationships>"#
    )?;
    for (i, paras) in slides.iter().enumerate() {
        let body: String = paras
            .iter()
            .map(|p| {
                let p = p.replace('&', "&amp;").replace('<', "&lt;");
                format!(r#"<a:p><a:r><a:rPr lang="en-US"/><a:t>{p}</a:t></a:r></a:p>"#)
            })
            .collect();
        zip.start_file(format!("ppt/slides/slide{}.xml", i + 1), opts)?;
        write!(
            zip,
            r#"<?xml version="1.0" encoding="UTF-8"?><p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:spTree><p:sp><p:txBody>{body}</p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#
        )?;
    }
    zip.finish()?;
    Ok(())
}

/// An A4 PDF with one line of Helvetica text per string on each page. Needs PDFium.
pub fn pdf(path: &Path, pages: &[&[&str]]) -> Result<()> {
    use pdfium_render::prelude::*;
    let pdfium = crate::pdf::pdfium()?;
    let mut doc = pdfium.create_new_pdf().map_err(|e| anyhow!("{e}"))?;
    let font = doc.fonts_mut().helvetica();
    for lines in pages {
        let mut page = doc
            .pages_mut()
            .create_page_at_end(PdfPagePaperSize::a4())
            .map_err(|e| anyhow!("{e}"))?;
        for (i, line) in lines.iter().enumerate() {
            page.objects_mut()
                .create_text_object(
                    PdfPoints::new(72.0),
                    PdfPoints::new(760.0 - 24.0 * i as f32),
                    line,
                    font,
                    PdfPoints::new(14.0),
                )
                .map_err(|e| anyhow!("{e}"))?;
        }
    }
    doc.save_to_file(path).map_err(|e| anyhow!("{e}"))?;
    Ok(())
}
