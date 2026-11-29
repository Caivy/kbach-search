# Granite Embedding R2 97m on ONNX Runtime replaces EmbeddingGemma 2 and llama.cpp

Meaning search uses IBM's `ibm-granite/granite-embedding-97m-multilingual-r2` (384-d, CLS pooling, Apache-2.0) from the ONNX files IBM publishes in that repo, run through ONNX Runtime with DirectML on any Windows GPU and the CPU as fallback. EmbeddingGemma 2 and the vendored llama.cpp are removed from both the CLI and the app, so there is one model and one runtime to build for Windows. We picked R2 97m over the R1 107m model that the Gety app ships because Khmer is on R2's supported-language list and not on R1's; the two are compared once on the eval, and R1 is used only if it clearly wins on the Khmer queries.

## Consequences

- Existing indexes hold 768-d Gemma vectors and must be re-embedded; the model fingerprint check already refuses to mix them.
- No model conversion or optimisation step of our own: IBM's repo already has `onnx/model.onnx` (fp32) and `onnx/model_quint8_avx2.onnx` (int8 CPU).
