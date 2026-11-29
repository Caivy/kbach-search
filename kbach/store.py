"""Local persistent index: manifest.json (files, passages, status) + per-model embedding cache."""
import hashlib
import json
import os
import time
from contextlib import contextmanager
from tempfile import NamedTemporaryFile
from dataclasses import dataclass, field
from pathlib import Path

import numpy as np

from . import models
from .extract import SUPPORTED, LEGACY, extract

VERSION = 1


@contextmanager
def atomic_cache_write(path: Path):
    with NamedTemporaryFile(dir=path.parent, delete=False) as output:
        temporary = Path(output.name)
        try:
            yield output
            output.flush()
            temporary.replace(path)
        finally:
            temporary.unlink(missing_ok=True)


def default_cache_dir(root: Path) -> Path:
    base = Path(os.environ.get("KBACH_CACHE", Path.home() / ".cache" / "kbach"))
    return base / hashlib.sha1(str(root.resolve()).encode()).hexdigest()[:12]


def _sha(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for b in iter(lambda: f.read(1 << 20), b""):
            h.update(b)
    return h.hexdigest()


@dataclass
class Index:
    root: Path
    cache: Path
    files: dict = field(default_factory=dict)  # rel -> record

    # ---- manifest ----
    @property
    def manifest_path(self): return self.cache / "manifest.json"

    @classmethod
    def open(cls, root: Path, cache: Path | None = None):
        root = Path(root).resolve()
        cache = Path(cache) if cache else default_cache_dir(root)
        idx = cls(root, cache)
        if idx.manifest_path.exists():
            data = json.loads(idx.manifest_path.read_text())
            if data.get("version") == VERSION:
                idx.files = data["files"]
        return idx

    def save(self):
        self.cache.mkdir(parents=True, exist_ok=True)
        data = {"version": VERSION, "root": str(self.root), "files": self.files}
        with atomic_cache_write(self.manifest_path) as output:
            output.write(json.dumps(data, ensure_ascii=False).encode())

    # ---- scan / extract ----
    def scan(self):
        """Walk root; (re)extract changed files. Returns stats."""
        stats = {"new": 0, "changed": 0, "unchanged": 0, "removed": 0, "errors": 0, "skipped": []}
        seen = set()
        for p in sorted(self.root.rglob("*")):
            if not p.is_file() or any(part.startswith(".") for part in p.relative_to(self.root).parts):
                continue
            rel = p.relative_to(self.root).as_posix()
            ext = p.suffix.lower()
            if ext not in SUPPORTED:
                stats["skipped"].append((rel, "legacy format unsupported (convert to docx/xlsx)"
                                         if ext in LEGACY else "unsupported extension"))
                continue
            seen.add(rel)
            st = p.stat()
            old = self.files.get(rel)
            if old and old["size"] == st.st_size and old["mtime_ns"] == st.st_mtime_ns:
                stats["unchanged"] += 1
                continue
            sha = _sha(p)
            if old and old["sha256"] == sha:
                old.update(size=st.st_size, mtime_ns=st.st_mtime_ns)
                stats["unchanged"] += 1
                continue
            rec = {"size": st.st_size, "mtime_ns": st.st_mtime_ns, "sha256": sha, "status": "ok",
                   "error": None, "warnings": [], "passages": []}
            try:
                ex = extract(p)
                rec["passages"] = [{"loc": x.loc, "text": x.text} for x in ex.passages]
                rec["warnings"] = ex.warnings
                if not ex.passages:
                    rec["status"] = "no-text"
                    rec["warnings"].append("no text extracted; searchable by filename only")
            except Exception as e:  # corrupt / encrypted / etc.
                rec["status"] = "error"
                rec["error"] = f"{type(e).__name__}: {e}"
                stats["errors"] += 1
            stats["changed" if old else "new"] += 1
            self.files[rel] = rec
        for rel in list(self.files):
            if rel not in seen:
                del self.files[rel]
                stats["removed"] += 1
        self.save()
        return stats

    # ---- passages as flat list (filename passage first for every file) ----
    def flat(self):
        out = []  # (rel, loc, text)
        for rel, rec in self.files.items():
            out.append((rel, "filename", Path(rel).stem))
            for p in rec["passages"]:
                out.append((rel, p["loc"], p["text"]))
        return out

    # ---- embeddings ----
    def _emb_path(self, key): return self.cache / f"emb_{key}.npz"

    def _load_emb(self, key):
        p = self._emb_path(key)
        if p.exists():
            z = np.load(p, allow_pickle=False)
            return dict(zip(z["hashes"].tolist(), z["vecs"]))
        return {}

    def embed(self, key: str):
        """Embed all passages for model `key` (cached by input-text hash). Returns (matrix, stats)."""
        spec = models.MODELS[key]
        flat = self.flat()
        inputs = [spec.d(Path(rel).stem, text) for rel, _, text in flat]
        hashes = [hashlib.sha1((spec.hf_id + "\0" + t).encode()).hexdigest() for t in inputs]
        cache = self._load_emb(key)
        todo = [i for i, h in enumerate(hashes) if h not in cache]
        t0 = time.time()
        if todo:
            order = sorted(todo, key=lambda i: len(inputs[i]))  # length-sorted batches = less padding
            vecs = models.encode(key, [inputs[i] for i in order])
            for i, v in zip(order, vecs):
                cache[hashes[i]] = v
            keep = set(hashes)
            cache = {h: v for h, v in cache.items() if h in keep}
            self.cache.mkdir(parents=True, exist_ok=True)
            with atomic_cache_write(self._emb_path(key)) as output:
                np.savez(output, hashes=np.array(list(cache)), vecs=np.stack(list(cache.values())))
        mat = np.stack([cache[h] for h in hashes]) if hashes else np.zeros((0, 1), np.float32)
        return mat, {"passages": len(hashes), "embedded_now": len(todo), "cached": len(hashes) - len(todo),
                     "seconds": round(time.time() - t0, 2)}
