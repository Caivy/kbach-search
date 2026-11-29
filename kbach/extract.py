"""Per-format text extraction. Each extractor returns Passage list; failures raise."""
from dataclasses import dataclass, field
from pathlib import Path

SUPPORTED = {".txt", ".md", ".docx", ".xlsx", ".pdf"}
LEGACY = {".doc", ".xls", ".ppt", ".pptx"}
MAX_CHARS = 700  # soft chunk size for long text


@dataclass
class Passage:
    loc: str
    text: str


@dataclass
class Extraction:
    passages: list = field(default_factory=list)
    warnings: list = field(default_factory=list)


def _chunks(text: str, loc: str, limit: int = MAX_CHARS):
    """Split long text on paragraph/sentence boundaries; keep location label."""
    text = text.strip()
    if not text:
        return []
    if len(text) <= limit:
        return [Passage(loc, text)]
    out, cur = [], ""
    for part in text.replace("។", "។\n").replace(". ", ".\n").splitlines():
        if cur and len(cur) + len(part) > limit:
            out.append(cur)
            cur = ""
        cur = (cur + " " + part).strip()
    if cur:
        out.append(cur)
    return [Passage(f"{loc} (part {i+1})", c) for i, c in enumerate(out)]


def _txt(path: Path) -> Extraction:
    raw = path.read_bytes()
    ex = Extraction()
    text = None
    for enc in ("utf-8-sig", "utf-16"):
        try:
            text = raw.decode(enc)
            break
        except UnicodeError:
            continue
    if text is None:
        text = raw.decode("utf-8", errors="replace")
        ex.warnings.append("not valid UTF-8; decoded with replacement characters")
    for n, blk in enumerate(text.replace("\r\n", "\n").split("\n\n"), start=1):
        ex.passages += _chunks(blk, f"paragraph {n}")
    return ex


def _docx(path: Path) -> Extraction:
    import docx
    from docx.table import Table
    from docx.text.paragraph import Paragraph

    d = docx.Document(str(path))
    ex = Extraction()
    pn = tn = 0
    for child in d.element.body.iterchildren():
        tag = child.tag.rsplit("}", 1)[-1]
        if tag == "p":
            p = Paragraph(child, d)
            if p.text.strip():
                pn += 1
                ex.passages += _chunks(p.text, f"paragraph {pn}")
        elif tag == "tbl":
            tn += 1
            t = Table(child, d)
            rows = []
            for r in t.rows:
                cells, seen = [], set()
                for c in r.cells:  # merged cells repeat the same object
                    if id(c._tc) in seen:
                        continue
                    seen.add(id(c._tc))
                    cells.append(c.text.strip())
                rows.append(cells)
            if not rows:
                continue
            header = rows[0]
            if len(rows) == 1:
                ex.passages.append(Passage(f"table {tn} row 1", " | ".join(header)))
            for i, cells in enumerate(rows[1:], start=2):
                kv = [f"{h}: {v}" if h else v for h, v in zip(header, cells) if v]
                if kv:
                    ex.passages.append(Passage(f"table {tn} row {i}", " | ".join(kv)))
    return ex


def _cell(v) -> str:
    if v is None:
        return ""
    if isinstance(v, float) and v.is_integer():
        return str(int(v))
    return str(v).strip()  # strings keep leading zeros exactly


def _xlsx(path: Path) -> Extraction:
    import openpyxl

    wb = openpyxl.load_workbook(str(path), read_only=True, data_only=True)
    ex = Extraction()
    for ws in wb.worksheets:
        header = None
        ex.passages.append(Passage(f"sheet '{ws.title}'", f"Sheet: {ws.title}"))
        for idx, row in enumerate(ws.iter_rows(values_only=True), start=1):
            vals = [_cell(v) for v in row]
            if not any(vals):
                continue
            if header is None:
                header = vals
                ex.passages.append(Passage(f"sheet '{ws.title}' header", " | ".join(v for v in vals if v)))
                continue
            kv = [f"{h}: {v}" if h else v for h, v in zip(header, vals) if v]
            ex.passages.append(Passage(f"sheet '{ws.title}' row {idx}", " | ".join(kv)))
    if ws_formulas_uncached(path):
        ex.warnings.append("some formula cells have no cached value (never opened in Excel); they are indexed empty")
    return ex


def ws_formulas_uncached(path: Path) -> bool:
    import openpyxl
    try:
        wf = openpyxl.load_workbook(str(path), read_only=True, data_only=False)
        wv = openpyxl.load_workbook(str(path), read_only=True, data_only=True)
        for a, b in zip(wf.worksheets, wv.worksheets):
            for ra, rb in zip(a.iter_rows(values_only=True), b.iter_rows(values_only=True)):
                for x, y in zip(ra, rb):
                    if isinstance(x, str) and x.startswith("=") and y is None:
                        return True
    except Exception:
        return False
    return False


def _pdf(path: Path) -> Extraction:
    """Prefer poppler's pdftotext (handles shaped Khmer far better than pypdf); fall back to pypdf."""
    import shutil
    import subprocess

    from pypdf import PdfReader

    r = PdfReader(str(path))
    if r.is_encrypted:
        raise ValueError("password-protected PDF")
    ex = Extraction()
    if shutil.which("pdftotext"):
        out = subprocess.run(["pdftotext", "-enc", "UTF-8", str(path), "-"], capture_output=True, timeout=120)
        if out.returncode != 0:
            raise RuntimeError("pdftotext failed: " + out.stderr.decode("utf-8", "replace")[:200])
        pages = out.stdout.decode("utf-8", "replace").split("\f")[: len(r.pages)]
    else:
        ex.warnings.append("pdftotext (poppler) not found; using pypdf, which garbles shaped Khmer PDFs")
        pages = [(pg.extract_text() or "") for pg in r.pages]
    empty = []
    for i, text in enumerate(pages, start=1):
        text = " ".join(text.split()) if "\n\n" not in text else text.strip()
        if not text.strip():
            empty.append(i)
            continue
        if any(ord(c) < 32 and c not in "\t\n" for c in text):
            ex.warnings.append(f"page {i}: control characters in extracted text (broken font encoding?)")
        ex.passages += _chunks(text.replace("\n", " "), f"page {i}")
    if empty:
        ex.warnings.append(f"no extractable text on page(s) {empty} (scan? OCR is not included in this MVP)")
    return ex


EXTRACTORS = {".txt": _txt, ".md": _txt, ".docx": _docx, ".xlsx": _xlsx, ".pdf": _pdf}


def extract(path: Path) -> Extraction:
    return EXTRACTORS[path.suffix.lower()](path)
