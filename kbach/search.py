"""Hybrid search: pinned exact/prefix/substring lexical hits + (fused) semantic file ranking."""
from dataclasses import dataclass, field
from pathlib import Path

import numpy as np

from . import models
from .textnorm import norm, identifiers, is_identifier_query, clip

RRF_K = 60
# Abstention gate: a model contributes only if its best file score is an outlier among all files'
# best scores: z = (top - mean) / std >= Z_MIN. Raw cosines are useless for this (E5-family scores
# cluster in 0.78-0.90 whether or not the answer exists). Calibrated on 24 demo queries only -- re-tune.
Z_MIN = {"khm": 1.5, "e5": 1.5, "gemma": 1.5}
TOP_PER_MODEL = 5


@dataclass
class Hit:
    file: str
    lex_tier: int = 0            # 5 exact id/filename, 4 filename prefix, 3 filename/content substring
    lex_reason: str = ""
    loc: str = ""
    snippet: str = ""
    sem: dict = field(default_factory=dict)       # model -> best cosine
    sem_rank: dict = field(default_factory=dict)  # model -> rank
    z: dict = field(default_factory=dict)
    fused: float = 0.0


def lexical(index, query: str):
    q = norm(query).strip()
    if len(q) < 2:
        return {}
    qid = is_identifier_query(query)
    hits = {}

    def put(rel, tier, why, loc="", snip=""):
        h = hits.get(rel)
        if h is None or tier > h.lex_tier:
            hits[rel] = Hit(rel, tier, why, loc, snip)
        return hits[rel]

    for rel, rec in index.files.items():
        name, stem = norm(Path(rel).name), norm(Path(rel).stem)
        if q in (name, stem):
            put(rel, 5, "exact filename", "filename", Path(rel).name)
        elif name.startswith(q) or stem.startswith(q):
            put(rel, 4, "filename prefix", "filename", Path(rel).name)
        elif q in name:
            put(rel, 3, "filename substring", "filename", Path(rel).name)
        for p in rec["passages"]:
            n = norm(p["text"])
            if qid:
                ids = identifiers(p["text"])
                if q in ids:
                    put(rel, 5, "exact identifier", p["loc"], clip(p["text"]))
                    continue
                if any(i.startswith(q) for i in ids) and len(q) >= 3:
                    put(rel, 3, "identifier prefix", p["loc"], clip(p["text"]))
                    continue
            if len(q) >= 3 and q in n:
                put(rel, 3, "content substring", p["loc"], clip(p["text"]))
    return hits


class Searcher:
    def __init__(self, index, model_keys):
        self.index = index
        self.keys = list(model_keys)
        self.flat = index.flat()
        self.mats = {}
        self.estats = {}
        for k in self.keys:
            self.mats[k], self.estats[k] = index.embed(k)
        self._memo = {}

    def semantic(self, key, query):
        memo = self._memo.setdefault((key, query), None)
        if memo is not None:
            return memo
        spec = models.MODELS[key]
        qv = models.encode(key, [spec.q(query)])[0]
        sims = self.mats[key] @ qv
        best, where = {}, {}
        for i, (rel, loc, text) in enumerate(self.flat):
            if sims[i] > best.get(rel, -1):
                best[rel], where[rel] = float(sims[i]), (loc, text)
        self._memo[(key, query)] = (best, where)
        return best, where

    def search(self, query, top=5, use_lexical=True, z_min=None, keys=None):
        hits = lexical(self.index, query) if use_lexical else {}
        allhits = dict(hits)
        # identifier-looking queries (INV-2031-9999) are lexical-only: embeddings only add noise there
        semantic_keys = [] if (use_lexical and is_identifier_query(query)) else (keys if keys is not None else self.keys)
        for k in semantic_keys:
            best, where = self.semantic(k, query)
            vals = np.array(list(best.values()))
            if len(vals) < 3:
                continue
            z = (vals.max() - vals.mean()) / (vals.std() or 1.0)
            thr = z_min if isinstance(z_min, (int, float)) else (z_min or {}).get(k, Z_MIN[k])
            if z < thr:
                continue  # model abstains: no confident match
            ranked = sorted(best, key=best.get, reverse=True)[:TOP_PER_MODEL]
            for r, rel in enumerate(ranked, start=1):
                h = allhits.setdefault(rel, Hit(rel))
                h.sem[k], h.sem_rank[k], h.z[k] = best[rel], r, float(z)
                h.fused += 1.0 / (RRF_K + r)
                if not h.loc:
                    h.loc, h.snippet = where[rel][0], clip(where[rel][1])
        out = sorted(allhits.values(), key=lambda h: (-h.lex_tier, -h.fused))
        return out[:top]
