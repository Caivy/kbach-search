"""Export the Python MVP's labeled demo queries and extraction checks for the Rust eval (no edits to kbach/).

Run from the project root:  .venv/bin/python kbach-rs/scripts/export_demo_eval.py
"""
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from kbach import demo  # noqa: E402

out = Path(__file__).resolve().parents[1] / "kbach-core" / "eval" / "demo_eval.json"
out.write_text(json.dumps({
    "queries": [{"category": c, "query": q, "want": sorted(w)} for c, q, w in demo.Q],
    "extract_checks": [{"file": f, "needle": n, "loc": loc} for f, checks in demo.EXTRACT_CHECKS.items()
                       for n, loc in checks],
    # Python MVP results (README.md, hybrid mode, top-1 correct per category)
    "python_hybrid": {
        "lexical": {"exact": 5, "prefix": 3, "substring": 2, "zwsp": 1, "meaning_km": 0, "en_to_km": 0, "km_to_en": 0, "absent": 3},
        "gemma": {"exact": 5, "prefix": 3, "substring": 2, "zwsp": 1, "meaning_km": 3, "en_to_km": 4, "km_to_en": 0, "absent": 3},
        "dual": {"exact": 5, "prefix": 3, "substring": 2, "zwsp": 1, "meaning_km": 3, "en_to_km": 3, "km_to_en": 1, "absent": 3},
    },
}, ensure_ascii=False, indent=1))
print(f"wrote {out}: {len(demo.Q)} queries")
