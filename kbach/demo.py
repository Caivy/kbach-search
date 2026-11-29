"""Tiny bilingual (Khmer/English) demo corpus, labeled queries, and extraction checks."""
from pathlib import Path

Z = "​"  # zero-width space, used to test ZWSP-insensitive matching

TXT = {
    "វិក្កយបត្រ-ខែមករា.txt":
        "វិក្កយបត្រលេខ INV-2025-0042\nកាលបរិច្ឆេទ៖ ៣១ មករា ២០២៥\nអតិថិជន៖ ក្រុមហ៊ុន អង្គរ ត្រេដីង\n"
        "សេវាកម្ម៖ ការផ្គត់ផ្គង់ក្រដាសការិយាល័យ និងសម្ភារៈសរសេរ\nចំនួនទឹកប្រាក់សរុប៖ ១,២០០ ដុល្លារអាមេរិក\n"
        "សូមបង់ប្រាក់ក្នុងរយៈពេល ៣០ ថ្ងៃ។",
    "ផែនការសុខភាពសហគមន៍.txt":
        Z.join(["ផែនការ", "សុខភាព", "សហគមន៍", "ប្រចាំឆ្នាំ។ ", "មណ្ឌលសុខភាព", "នឹងចាក់", "វ៉ាក់សាំង", "ដល់កុមារ ",
                "និងផ្តល់", "ការពិគ្រោះជំងឺ", "ដោយឥតគិតថ្លៃ។"]),
    "school-construction-minutes.txt":
        "Meeting minutes. The committee approved building two new classrooms at the primary school in "
        "Battambang. Contractor selection will be finalised in March. Budget approved: $18,000.",
    "travel-policy.txt":
        "Business travel must be approved by a manager in advance. Economy class only. Hotel stays are "
        "capped at $80 per night. Submit all receipts within 14 days of returning.",
}


def seed(root: Path):
    import docx
    import openpyxl
    from fpdf import FPDF

    root.mkdir(parents=True, exist_ok=True)
    for name, text in TXT.items():
        (root / name).write_text(text, encoding="utf-8")

    # Khmer lease .docx with a table
    d = docx.Document()
    d.add_paragraph("កិច្ចសន្យាជួលផ្ទះ លេខ LSE-2025-0815")
    d.add_paragraph("កិច្ចសន្យានេះធ្វើឡើងរវាងម្ចាស់ផ្ទះ និងអ្នកជួល សម្រាប់ផ្ទះមួយខ្នងស្ថិតនៅក្រុងសៀមរាប។ រយៈពេលជួលគឺ ១២ ខែ។")
    t = d.add_table(rows=3, cols=2)
    for r, row in enumerate([["ប្រភេទ", "ចំនួន"], ["ថ្លៃជួលប្រចាំខែ", "៣៥០ ដុល្លារ"], ["ប្រាក់កក់", "៧០០ ដុល្លារ"]]):
        for c, v in enumerate(row):
            t.cell(r, c).text = v
    d.save(root / "កិច្ចសន្យាជួលផ្ទះ.docx")

    # English handbook .docx with a table
    d = docx.Document()
    d.add_paragraph("Employee handbook. Employees are entitled to 18 days of paid annual leave. "
                    "Sick leave requires a doctor's note after two days.")
    t = d.add_table(rows=4, cols=2)
    for r, row in enumerate([["Leave type", "Days"], ["Annual", "18"], ["Sick", "10"], ["Maternity", "90"]]):
        for c, v in enumerate(row):
            t.cell(r, c).text = v
    d.save(root / "employee-handbook.docx")

    # Khmer payroll .xlsx (sheet name + headers + rows)
    wb = openpyxl.Workbook()
    ws = wb.active
    ws.title = "ខែមករា"
    ws.append(["លេខកូដបុគ្គលិក", "ឈ្មោះ", "តួនាទី", "ប្រាក់ខែគោល (ដុល្លារ)", "ប្រាក់ឧបត្ថម្ភ"])
    ws.append(["EMP-0017", "សុខ ចាន់ណា", "គណនេយ្យករ", 450, 30])
    ws.append(["EMP-0018", "ហេង វិចិត្រ", "អ្នកបើកបរ", 300, 20])
    ws.append(["EMP-0019", "ម៉ម សុភ័ក្ត្រ", "គ្រូបង្រៀន", 380, 25])
    wb.save(root / "បញ្ជីបៀវត្ស.xlsx")

    # English vendor invoices .xlsx (similar-looking identifiers, leading zeros kept as text)
    wb = openpyxl.Workbook()
    ws = wb.active
    ws.title = "Invoices"
    ws.append(["Invoice No", "Vendor", "Amount", "Status"])
    ws.append(["INV-2025-0043", "Mekong Supplies", 1150.00, "Paid"])
    ws.append(["INV-2025-0044", "Phnom Penh Print", 320.50, "Unpaid"])
    ws.append(["INV-2025-0420", "Tonle Sap Logistics", 75, "Paid"])
    wb.save(root / "vendor-invoices-2025.xlsx")

    import html
    import shutil
    import subprocess
    import tempfile

    def pdf(path, pages, khmer):
        if shutil.which("chromium"):  # real browser PDF: proper Khmer shaping + ToUnicode map
            body = "".join(f'<p style="page-break-before:{"always" if i else "auto"}">{html.escape(t)}</p>'
                           for i, t in enumerate(pages))
            with tempfile.TemporaryDirectory() as td:
                h = Path(td) / "p.html"
                h.write_text(f"<meta charset=utf-8><body style=\"font-family:'Noto Sans Khmer',sans-serif;"
                             f"font-size:15pt\">{body}", encoding="utf-8")
                subprocess.run(["chromium", "--headless", "--no-sandbox", "--disable-gpu", "--no-pdf-header-footer",
                                f"--print-to-pdf={path}", str(h)], check=True, capture_output=True)
            return
        f = FPDF()  # fallback: fpdf2 (its shaped-Khmer PDFs extract poorly)
        if khmer:
            f.add_font("K", "", "/usr/share/fonts/noto/NotoSansKhmer-Regular.ttf")
            f.set_font("K", size=14)
            f.set_text_shaping(True)
        else:
            f.set_font("Helvetica", size=12)
        for text in pages:
            f.add_page()
            f.multi_cell(0, 9, text)
        f.output(str(path))

    pdf(root / "របាយការណ៍ទឹកស្អាត.pdf", [
        "របាយការណ៍គម្រោងផ្គត់ផ្គង់ទឹកស្អាតដល់ភូមិ។ គម្រោងនេះបានជីកអណ្តូងចំនួន ១២ កន្លែង ដើម្បីឱ្យប្រជាជនមានទឹកស្អាតប្រើប្រាស់។",
        "ថវិកាសរុបសម្រាប់គម្រោងគឺ ២៥,០០០ ដុល្លារ។ ការងារត្រូវបានបញ្ចប់នៅខែកញ្ញា។"], khmer=True)
    pdf(root / "road-maintenance-report.pdf", [
        "Road maintenance report. Crews repaired 14 kilometres of rural roads damaged by the rainy season.",
        "Total cost was $42,000. Remaining potholes will be patched before the next monsoon."], khmer=False)


# ---- labeled queries: (category, query, set of acceptable top-1 files) ----
# category: exact | prefix | substring | zwsp | meaning_km | en_to_km | km_to_en | absent
Q = [
    ("exact", "INV-2025-0042", {"វិក្កយបត្រ-ខែមករា.txt"}),
    ("exact", "INV-2025-0043", {"vendor-invoices-2025.xlsx"}),
    ("exact", "EMP-0017", {"បញ្ជីបៀវត្ស.xlsx"}),
    ("exact", "LSE-2025-0815", {"កិច្ចសន្យាជួលផ្ទះ.docx"}),
    ("exact", "travel-policy.txt", {"travel-policy.txt"}),
    ("prefix", "វិក្ក", {"វិក្កយបត្រ-ខែមករា.txt"}),
    ("prefix", "school-con", {"school-construction-minutes.txt"}),
    ("prefix", "បញ្ជី", {"បញ្ជីបៀវត្ស.xlsx"}),
    ("substring", "សន្យាជួល", {"កិច្ចសន្យាជួលផ្ទះ.docx"}),
    ("substring", "ត្រេដីង", {"វិក្កយបត្រ-ខែមករា.txt"}),
    ("zwsp", "សុខភាពសហគមន៍", {"ផែនការសុខភាពសហគមន៍.txt"}),
    ("meaning_km", "ឯកសារឈ្នួលលំនៅដ្ឋាន", {"កិច្ចសន្យាជួលផ្ទះ.docx"}),
    ("meaning_km", "តារាងបើកប្រាក់ឈ្នួលបុគ្គលិក", {"បញ្ជីបៀវត្ស.xlsx"}),
    ("meaning_km", "ទឹកផឹកស្អាតសម្រាប់ប្រជាជនក្នុងភូមិ", {"របាយការណ៍ទឹកស្អាត.pdf"}),
    ("en_to_km", "house rental agreement", {"កិច្ចសន្យាជួលផ្ទះ.docx"}),
    ("en_to_km", "staff salary list", {"បញ្ជីបៀវត្ស.xlsx"}),
    ("en_to_km", "clean water for villages", {"របាយការណ៍ទឹកស្អាត.pdf"}),
    ("en_to_km", "child vaccination programme", {"ផែនការសុខភាពសហគមន៍.txt"}),
    ("km_to_en", "ច្បាប់ឈប់សម្រាក", {"employee-handbook.docx"}),
    ("km_to_en", "ការជួសជុលផ្លូវ", {"road-maintenance-report.pdf"}),
    ("km_to_en", "សាលារៀនថ្មី", {"school-construction-minutes.txt"}),
    ("km_to_en", "គោលការណ៍ធ្វើដំណើរ", {"travel-policy.txt"}),
    ("absent", "nuclear submarine launch codes", set()),
    ("absent", "យន្តហោះចម្បាំង", set()),
    ("absent", "INV-2031-9999", set()),
]

# ---- extraction checks (independent of search): file -> [(substring that must be in extracted text, location prefix)]
EXTRACT_CHECKS = {
    "វិក្កយបត្រ-ខែមករា.txt": [("INV-2025-0042", "paragraph"), ("អង្គរ ត្រេដីង", "paragraph")],
    "ផែនការសុខភាពសហគមន៍.txt": [("ផែនការ", "paragraph")],
    "កិច្ចសន្យាជួលផ្ទះ.docx": [("LSE-2025-0815", "paragraph"), ("ប្រភេទ: ថ្លៃជួលប្រចាំខែ | ចំនួន: ៣៥០ ដុល្លារ", "table 1 row 2"),
                                ("ប្រភេទ: ប្រាក់កក់ | ចំនួន: ៧០០ ដុល្លារ", "table 1 row 3")],
    "employee-handbook.docx": [("Maternity", "table 1"), ("Leave type: Sick | Days: 10", "table 1 row 3")],
    "បញ្ជីបៀវត្ស.xlsx": [("លេខកូដបុគ្គលិក: EMP-0017 | ឈ្មោះ: សុខ ចាន់ណា", "sheet 'ខែមករា' row 2"),
                         ("ប្រាក់ខែគោល (ដុល្លារ): 300", "sheet 'ខែមករា' row 3")],
    "vendor-invoices-2025.xlsx": [("Invoice No: INV-2025-0044 | Vendor: Phnom Penh Print | Amount: 320.5",
                                   "sheet 'Invoices' row 3")],
    "របាយការណ៍ទឹកស្អាត.pdf": [("ទឹកស្អាត", "page 1"), ("២៥,០០០", "page 2")],
    "road-maintenance-report.pdf": [("14 kilometres", "page 1"), ("$42,000", "page 2")],
}
