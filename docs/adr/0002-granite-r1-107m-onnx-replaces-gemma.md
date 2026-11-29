# Granite Embedding R1 107m on ONNX Runtime replaces EmbeddingGemma 2 and llama.cpp

Meaning search uses `ibm-granite/granite-embedding-107m-multilingual` (R1, 384-d, CLS pooling, 512 tokens, Apache-2.0) from the `gety-ai/granite-embedding-107m-multilingual-onnx` export, run through ONNX Runtime with DirectML on any Windows GPU and the CPU as fallback; EmbeddingGemma 2 and the vendored llama.cpp are gone, so there is one runtime to build for Windows. This is surprising because Khmer is not on R1's language list while it is on R2's, but a same-settings bakeoff (`docs/verification/model-bakeoff.md`, filename embedded with each passage) scored R1 22/25 on the demo eval at 20.4 passages/s on CPU, against R2 97m 18/25 at 8.0, R2 311m 24/25 at 2.5, and EmbeddingGemma 2 on ONNX 20/25 at 2.0.

## Considered Options

- Granite R2 97m (Khmer listed): below the 19/25 bar.
- Granite R2 311m: best score, but 8x slower indexing and a 1.2 GB model; stays in the model registry as the upgrade path if R1 disappoints on real drives.

## Consequences

- The model is chosen from a registry by id, and the index fingerprint refuses vectors from another model, so switching later means a re-embed, not a code change.
- The demo is 25 LLM-written queries; real-drive quality is still to be judged by the user.
