"""Cold and warm search latency for kbach-rs. Usage: python3 scripts/latency.py <folder> [query ...]

cold  = a fresh `kbach-rs search` process per query (open index + load vectors + load model + embed + rank),
        measured as wall time around the process.
warm  = one resident `kbach-rs serve` process; each query sent as keyword-only (typing), then with meaning
        (uncached embed), then with meaning again (cached vector, as after embed-ahead).
Prints a table plus the medians. Needs an existing index (`kbach-rs index <folder>`).
"""
import json
import statistics
import subprocess
import sys
import time
from pathlib import Path

BIN = Path(__file__).resolve().parents[1] / "target" / "release" / "kbach-rs"
DEFAULT_QUERIES = [
    "factory use ABA.xlsx", "កហ", "direct debit consent", "software license terms", "sales orders",
    "ការអនុញ្ញាតឱ្យកាត់ប្រាក់ពីគណនី", "លក្ខខណ្ឌប្រើប្រាស់កម្មវិធី", "របាយការណ៍លក់",
]


def main():
    folder = sys.argv[1]
    queries = sys.argv[2:] or DEFAULT_QUERIES
    cold = []
    for q in queries:
        t0 = time.perf_counter()
        out = subprocess.run([BIN, "search", folder, q, "--json"], capture_output=True, text=True, check=True)
        wall = (time.perf_counter() - t0) * 1e3
        r = json.loads(out.stdout)
        cold.append((q, wall, r["open_ms"], r["model_ms"], r["timing"]["total_ms"], r["results"][:1]))

    p = subprocess.Popen([BIN, "serve", folder, "--preload"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    ready = json.loads(p.stdout.readline())

    def ask(req):
        p.stdin.write(json.dumps(req, ensure_ascii=False) + "\n")
        p.stdin.flush()
        return json.loads(p.stdout.readline())

    warm = []
    for q in queries:
        kw = ask({"q": q, "meaning": False})
        m1 = ask({"q": q})
        m2 = ask({"q": q})
        warm.append((q, kw["timing"]["total_ms"], m1["timing"]["total_ms"], m1["timing"]["embed_ms"], m2["timing"]["total_ms"]))
    p.stdin.close()
    p.wait()

    print(f"index: {ready['files']} files, {ready['vectors']} vectors; serve startup: open {ready['open_ms']:.0f} ms, "
          f"model {ready['model_ms']:.0f} ms")
    print(f"{'query':34} {'cold wall':>9} {'open':>6} {'model':>6} {'query':>6} | {'warm kw':>7} {'warm+mean':>9} {'(embed)':>7} {'cached':>6}  (ms)")
    for (q, wall, op, mo, qt, _), (_, kw, m1, emb, m2) in zip(cold, warm):
        print(f"{q[:34]:34} {wall:9.0f} {op:6.0f} {mo:6.0f} {qt:6.1f} | {kw:7.2f} {m1:9.1f} {emb:7.1f} {m2:6.1f}")
    med = statistics.median
    print(f"median: cold wall {med(c[1] for c in cold):.0f} ms | warm keyword {med(w[1] for w in warm):.2f} ms, "
          f"warm meaning {med(w[2] for w in warm):.1f} ms, cached {med(w[4] for w in warm):.1f} ms")


if __name__ == "__main__":
    main()
