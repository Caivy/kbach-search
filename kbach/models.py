"""Embedding model registry. Prompts follow each model's official card."""
from dataclasses import dataclass
import numpy as np


@dataclass(frozen=True)
class ModelSpec:
    key: str
    hf_id: str
    note: str
    max_len: int = 256

    def q(self, text: str) -> str:
        raise NotImplementedError

    def d(self, title: str, text: str) -> str:
        raise NotImplementedError


class E5(ModelSpec):
    # E5 cards: "query: " / "passage: " prefixes are required for retrieval.
    def q(self, text): return "query: " + text
    def d(self, title, text): return f"passage: {title}. {text}"


class Gemma(ModelSpec):
    # google/embeddinggemma-2 README: prompt_name SearchQuery / Document.
    def q(self, text): return "task: search result | query: " + text
    def d(self, title, text): return f"title: {title} | text: {text}"


MODELS = {
    "khm": E5("khm", "alphaedge-ai/multilingual-e5-small-khm-32768",
              "vocab-trimmed (32,768 tokens) multilingual-e5-small for Khmer; MIT"),
    "e5": E5("e5", "intfloat/multilingual-e5-small", "untrimmed multilingual-e5-small; MIT"),
    "gemma": Gemma("gemma", "google/embeddinggemma-2",
                   "EmbeddingGemma 2 (text-only load, 768-d); Apache-2.0"),
}

_loaded = {}


def load(key: str):
    if key in _loaded:
        return _loaded[key]
    import torch
    from sentence_transformers import SentenceTransformer

    spec = MODELS[key]
    torch.set_num_threads(max(1, torch.get_num_threads()))
    kwargs = {}
    if key == "gemma":  # README: disable unused modality encoders (270M text-only)
        kwargs["config_kwargs"] = {"vision_config": None, "audio_config": None}
        kwargs["model_kwargs"] = {"dtype": torch.float32}
    m = SentenceTransformer(spec.hf_id, device="cpu", **kwargs)
    m.max_seq_length = spec.max_len
    _loaded[key] = m
    return m


def encode(key: str, texts: list, batch: int = 16) -> np.ndarray:
    if not texts:
        return np.zeros((0, 1), dtype=np.float32)
    m = load(key)
    v = m.encode(texts, batch_size=batch, normalize_embeddings=True, show_progress_bar=False,
                 convert_to_numpy=True)
    return v.astype(np.float32)
