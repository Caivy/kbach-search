import argparse
import json
import sys
from collections import defaultdict
from pathlib import Path

from . import demo, models
from .search import Searcher
from .store import Index

DUAL = ["khm", "gemma"]


def parse_models(s):
    if not s or s == "none":
        return []
    if s == "all":
        return list(models.MODELS)
    if s == "dual":
        return DUAL
    keys = s.split(",")
    for k in keys:
        if k not in models.MODELS:
            sys.exit(f"unknown model {k!r}; choose from {list(models.MODELS)} or 'dual' or 'none'")
    return keys


def open_index(a):
    return Index.open(Path(a.folder), Path(a.cache) if a.cache else None)


def print_report(idx, stats=None):
    print(f"folder : {idx.root}\ncache  : {idx.cache}  (manifest.json, emb_<model>.npz)")
    if stats:
        sk = stats.pop("skipped")
        print("scan   : " + ", ".join(f"{k}={v}" for k, v in stats.items()))
        for rel, why in sk:
            print(f"  SKIPPED {rel}: {why}")
    bad = 0
    for rel, r in idx.files.items():
        flag = {"ok": "ok", "no-text": "NO-TEXT", "error": "ERROR"}[r["status"]]
        print(f"  [{flag:7}] {rel}  passages={len(r['passages'])}")
        for w in r["warnings"]:
            print(f"      warning: {w}")
        if r["error"]:
            bad += 1
            print(f"      error: {r['error']}")
    print(f"files={len(idx.files)} errors={bad}")


def cmd_seed(a):
    demo.seed(Path(a.folder))
    print(f"seeded demo corpus in {a.folder}")


def cmd_index(a):
    idx = open_index(a)
    stats = idx.scan()
    print_report(idx, stats)
    for k in parse_models(a.models):
        _, st = idx.embed(k)
        print(f"embed {k} ({models.MODELS[k].hf_id}): {st}")


def cmd_report(a):
    print_report(open_index(a))


def cmd_extract(a):
    idx = open_index(a)
    idx.scan()
    for rel, r in idx.files.items():
        print(f"=== {rel} [{r['status']}]")
        for p in r["passages"]:
            print(f"  <{p['loc']}> {p['text']}")


def cmd_eval_extract(a):
    idx = open_index(a)
    idx.scan()
    ok = tot = 0
    for rel, checks in demo.EXTRACT_CHECKS.items():
        rec = idx.files.get(rel)
        for needle, loc in checks:
            tot += 1
            from .textnorm import norm
            hit = rec and any(norm(needle) in norm(p["text"]) and p["loc"].startswith(loc) for p in rec["passages"])
            ok += bool(hit)
            print(f"{'PASS' if hit else 'FAIL'}  {rel}: {needle!r} @ {loc}")
            if not hit and rec:
                print("      extracted:", [(p["loc"], p["text"][:80]) for p in rec["passages"]][:4])
    print(f"extraction checks: {ok}/{tot}")
    return 0 if ok == tot else 1


def cmd_search(a):
    idx = open_index(a)
    idx.scan()
    keys = parse_models(a.models)
    s = Searcher(idx, keys)
    res = s.search(a.query, top=a.top, use_lexical=not a.no_lexical, keys=keys)
    print(f"cache: {idx.cache} | models: {keys or 'lexical only'}")
    if not res:
        print("no results")
    for i, h in enumerate(res, 1):
        sem = " ".join(f"{k}={v:.3f}(#{h.sem_rank[k]})" for k, v in h.sem.items())
        tag = f"[{h.lex_reason}] " if h.lex_tier else ""
        print(f"{i}. {h.file}  {tag}fused={h.fused:.4f} {sem}\n     <{h.loc}> {h.snippet}")


def cmd_eval(a):
    idx = open_index(a)
    idx.scan()
    allkeys = ["khm", "e5", "gemma"] if a.models == "all" else parse_models(a.models)
    s = Searcher(idx, allkeys)
    modes = {"lexical": []}
    for k in allkeys:
        modes[k] = [k]
    if "khm" in allkeys and "gemma" in allkeys:
        modes["dual(khm+gemma)"] = ["khm", "gemma"]
    if "khm" in allkeys and "e5" in allkeys:
        modes["khm+e5"] = ["khm", "e5"]
    if len(allkeys) == 3:
        modes["all3"] = allkeys
    rows, detail = defaultdict(lambda: defaultdict(list)), []
    for cat, q, want in demo.Q:
        for mode, ks in modes.items():
            res = s.search(q, top=10, use_lexical=not a.no_lexical, keys=ks)
            files = [h.file for h in res]
            if cat == "absent":
                score, rr = (1.0 if not files else 0.0), 0.0
            else:
                rr = next((1.0 / (i + 1) for i, f in enumerate(files) if f in want), 0.0)
                score = 1.0 if files and files[0] in want else 0.0
            rows[(cat, mode)]["top1"].append(score)
            rows[(cat, mode)]["rr"].append(rr)
            top = res[0] if res else None
            detail.append({"cat": cat, "query": q, "mode": mode, "pass": bool(score), "top": files[:3],
                           "top_sem": top.sem if top else None, "lex": top.lex_reason if top else None})
    cats = list(dict.fromkeys(c for c, _, _ in demo.Q))
    w = max(len(m) for m in modes) + 2
    print(f"lexical pinning: {'OFF (semantic only)' if a.no_lexical else 'ON (hybrid)'}; top-1 correct / n   (absent: correct = empty result)")
    print(f"{'category':12}{'n':>3} " + "".join(f"{m:>{w}}" for m in modes))
    for c in cats:
        n = len(rows[(c, 'lexical')]['top1'])
        print(f"{c:12}{n:>3} " + "".join(f"{int(sum(rows[(c, m)]['top1'])):>{w-2}}/{n}" for m in modes))
    print(f"{'TOTAL':12}{len(demo.Q):>3} " + "".join(
        f"{int(sum(sum(rows[(c, m)]['top1']) for c in cats)):>{w-3}}/{len(demo.Q)}" for m in modes))
    nonabs = [c for c in cats if c != "absent"]
    print("MRR (non-absent): " + ", ".join(
        f"{m}={sum(sum(rows[(c, m)]['rr']) for c in nonabs) / sum(len(rows[(c, m)]['rr']) for c in nonabs):.3f}"
        for m in modes))
    out = idx.cache / ("eval_semantic_only.json" if a.no_lexical else "eval_hybrid.json")
    out.write_text(json.dumps(detail, ensure_ascii=False, indent=1))
    print(f"details: {out}")
    if a.verbose:
        for d in detail:
            if not d["pass"]:
                print("FAIL", d["mode"], d["cat"], repr(d["query"]), "->", d["top"][:2], d["top_sem"])


def cmd_scores(a):
    """Print best cosine per model for every labeled query (for threshold calibration)."""
    idx = open_index(a)
    idx.scan()
    keys = parse_models(a.models)
    s = Searcher(idx, keys)
    for cat, q, want in demo.Q:
        parts = []
        for k in keys:
            best, _ = s.semantic(k, q)
            top = max(best, key=best.get)
            parts.append(f"{k}: top={best[top]:.3f} ({'OK' if top in want else ('--' if not want else 'X')})")
        print(f"{cat:11} {q[:34]:36} " + " | ".join(parts))


def main(argv=None):
    ap = argparse.ArgumentParser(prog="kbach", description="Local Khmer/English document search MVP")
    sub = ap.add_subparsers(dest="cmd", required=True)

    def add(name, fn, folder=True, **kw):
        p = sub.add_parser(name, **kw)
        p.set_defaults(fn=fn)
        if folder:
            p.add_argument("folder")
            p.add_argument("--cache", help="cache dir (default ~/.cache/kbach/<hash-of-folder>)")
        return p

    add("seed", cmd_seed, folder=False).add_argument("folder")
    p = add("index", cmd_index); p.add_argument("--models", default="khm", help="khm,e5,gemma | dual | none")
    add("report", cmd_report)
    add("extract", cmd_extract)
    add("eval-extract", cmd_eval_extract)
    p = add("search", cmd_search); p.add_argument("query"); p.add_argument("--models", default="dual")
    p.add_argument("--top", type=int, default=5); p.add_argument("--no-lexical", action="store_true")
    p = add("eval", cmd_eval); p.add_argument("--models", default="all")
    p.add_argument("--no-lexical", action="store_true"); p.add_argument("--verbose", action="store_true")
    p = add("scores", cmd_scores); p.add_argument("--models", default="all")
    a = ap.parse_args(argv)
    sys.exit(a.fn(a) or 0)
