"""Measure candidates sequentially on fresh databases, with an unchanged 1.5 gate.

Download models and finish reference-vector checks before running this script.
Optional positional arguments select individual candidates to rerun.
"""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]
OUTPUT = ROOT / "docs/verification/bakeoff"
BINARY = ROOT / "kbach-rs/target/release/kbach-rs"
MODELS = ["granite-r2-97m", "granite-r2-97m-no-filename", "granite-r2-311m", "granite-r1-107m", "gemma"]
QUERIES = [
    "factory use ABA.xlsx", "កហ", "direct debit consent", "software license terms",
    "sales orders", "ការអនុញ្ញាតឱ្យកាត់ប្រាក់ពីគណនី",
    "លក្ខខណ្ឌប្រើប្រាស់កម្មវិធី", "របាយការណ៍លក់",
]


def run(arguments, log, env, **kwargs):
    with (OUTPUT / log).open("w") as stream:
        subprocess.run(arguments, env=env, stdout=stream, stderr=subprocess.STDOUT,
                       check=True, **kwargs)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("models", nargs="*", choices=MODELS, default=MODELS)
    models = parser.parse_args().models
    env = os.environ | {"KBACH_THREADS": str(len(os.sched_getaffinity(0)))}
    work = Path(tempfile.mkdtemp(prefix="kbach-bakeoff-"))
    OUTPUT.mkdir(parents=True, exist_ok=True)
    print(f"Databases: {work}; CPU threads: {env['KBACH_THREADS']}", flush=True)
    for model in models:
        control = model.endswith("-no-filename")
        args = [str(BINARY), "--model-id", model.removesuffix("-no-filename")]
        if control:
            args += ["--without-filename"]
        for corpus in (["demo/corpus"] if control else ["demo/corpus", "testing-document"]):
            name = corpus.replace("/", "-")
            base = args + ["--db", str(work / f"{model}-{name}.sqlite")]
            run(base + ["index", str(ROOT / corpus)], f"{model}-{name}-index.txt", env)
            if corpus == "demo/corpus":
                run(base + ["eval", str(ROOT / corpus), "--verbose"], f"{model}-eval.txt", env)
            else:
                run(base + ["serve", str(ROOT / corpus), "--top", "3", "--preload"],
                    f"{model}-queries.txt", env, text=True,
                    input="".join(json.dumps({"q": query}) + "\n" for query in QUERIES))
        print(f"{model} finished", flush=True)


if __name__ == "__main__":
    main()
