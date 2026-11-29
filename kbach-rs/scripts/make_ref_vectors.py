"""Regenerate fp32 sentence-transformers reference vectors."""
import json
import argparse
parser = argparse.ArgumentParser()
parser.add_argument("--repo", default="ibm-granite/granite-embedding-107m-multilingual")
parser.add_argument("--output", type=str)
args = parser.parse_args()
import torch
from pathlib import Path
from sentence_transformers import SentenceTransformer

def document(title, text):
    return f"{title}\n{text}"

inputs = [
    ("house rental agreement"),
    ("សន្យាជួល"),
    ("ការអនុញ្ញាតឱ្យកាត់ប្រាក់ពីគណនី"),
    ("INV-2025-0042"),
    document("កិច្ចសន្យាជួលផ្ទះ", "កិច្ចសន្យានេះធ្វើឡើងរវាងម្ចាស់ផ្ទះ និងអ្នកជួល សម្រាប់ផ្ទះមួយខ្នងស្ថិតនៅក្រុងសៀមរាប។ រយៈពេលជួលគឺ ១២ ខែ។"),
    document("travel-policy", "Business travel must be approved by a manager in advance. Economy class only."),
    document("Eula", "Sysinternals Software License Terms. These license terms are an agreement between Sysinternals and you."),
]

model = SentenceTransformer(args.repo, device="cpu", model_kwargs={"torch_dtype": torch.float32})
model.max_seq_length = 512
vecs = model.encode(inputs, normalize_embeddings=True)
out = Path(__file__).resolve().parents[1] / "kbach-core/tests/data/ref_vectors.json"
if args.output: out = Path(args.output)
out.write_text(json.dumps([{"text": t, "vec": v.tolist()} for t, v in zip(inputs, vecs)], ensure_ascii=False))
print(f"wrote {out}: {len(inputs)} vectors, dim {vecs.shape[1]}")
