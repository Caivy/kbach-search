"""Reference vectors for the llama.cpp embedding test, from the Python MVP's own gemma loader.

Run from the project root:  HF_HUB_OFFLINE=1 .venv/bin/python kbach-rs/scripts/make_ref_vectors.py
Writes kbach-rs/tests/data/ref_vectors.json: [{"text": <full model input incl. prompt>, "vec": [768 floats]}].
"""
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from kbach import models  # noqa: E402

g = models.MODELS["gemma"]
inputs = [
    g.q("house rental agreement"),
    g.q("សន្យាជួល"),
    g.q("ការអនុញ្ញាតឱ្យកាត់ប្រាក់ពីគណនី"),
    g.q("INV-2025-0042"),
    g.d("កិច្ចសន្យាជួលផ្ទះ", "កិច្ចសន្យានេះធ្វើឡើងរវាងម្ចាស់ផ្ទះ និងអ្នកជួល សម្រាប់ផ្ទះមួយខ្នងស្ថិតនៅក្រុងសៀមរាប។ រយៈពេលជួលគឺ ១២ ខែ។"),
    g.d("travel-policy", "Business travel must be approved by a manager in advance. Economy class only."),
    g.d("Eula", "Sysinternals Software License Terms. These license terms are an agreement between Sysinternals and you."),
]
vecs = models.encode("gemma", inputs)
out = Path(__file__).resolve().parents[1] / "tests" / "data" / "ref_vectors.json"
out.write_text(json.dumps([{"text": t, "vec": [round(float(x), 7) for x in v]} for t, v in zip(inputs, vecs)],
                          ensure_ascii=False))
m = models.load("gemma")
print(f"wrote {out}: {len(inputs)} vectors, dim {vecs.shape[1]}; max_seq_length={m.max_seq_length}")
for t in inputs:
    print(len(m.tokenizer(t)["input_ids"]), m.tokenizer(t)["input_ids"][:3], m.tokenizer(t)["input_ids"][-2:], t[:50])
