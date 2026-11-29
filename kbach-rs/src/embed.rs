//! EmbeddingGemma 2 through llama.cpp (ggml-org Q8_0 GGUF, text part only), mean pooling, L2-normalised.
//! Prompts are the model card's `SearchQuery` / `Document` prompts, identical to the Python MVP's.

use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use anyhow::{bail, Context, Result};
use llama_cpp_2::context::params::{LlamaContextParams, LlamaPoolingType};
use llama_cpp_2::context::LlamaContext;
use llama_cpp_2::llama_backend::LlamaBackend;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::params::LlamaModelParams;
use llama_cpp_2::model::LlamaModel;
use llama_cpp_2::token::LlamaToken;

pub const DIM: usize = 768;
/// Same truncation as the Python MVP (max_seq_length 256). Cost is linear in tokens (~1.4 ms/token on a
/// 12-core laptop CPU), so a full 1,800-char chunk (~450 tokens) would nearly double indexing time.
pub const MAX_TOKENS: usize = 256;
/// Tokens per decode call; sequences share one ubatch (non-causal attention needs a whole sequence in one).
/// Measured flat from 512 to 4096 tokens.
const BATCH_TOKENS: usize = 2048;
const MAX_SEQS: usize = 32;
pub const MODEL_FILE: &str = "embeddinggemma-2-Q8_0.gguf";
pub const MODEL_URL: &str =
    "https://huggingface.co/ggml-org/embeddinggemma-2-GGUF/resolve/main/embeddinggemma-2-Q8_0.gguf";

pub fn query_prompt(q: &str) -> String {
    format!("task: search result | query: {q}")
}

pub fn doc_prompt(title: &str, text: &str) -> String {
    format!("title: {title} | text: {text}")
}

pub fn default_model_path() -> PathBuf {
    if let Ok(p) = std::env::var("KBACH_MODEL") {
        return PathBuf::from(p);
    }
    crate::index::cache_base().join("models").join(MODEL_FILE)
}

fn backend() -> &'static LlamaBackend {
    static B: OnceLock<LlamaBackend> = OnceLock::new();
    B.get_or_init(|| {
        let mut b = LlamaBackend::init().expect("llama.cpp backend init");
        if std::env::var_os("KBACH_LLAMA_LOG").is_none() {
            b.void_logs();
        }
        b
    })
}

pub struct Embedder {
    model: &'static LlamaModel,
    ctx: LlamaContext<'static>,
    /// Identifies model file + settings; vectors from a different fingerprint are never mixed.
    pub fingerprint: String,
}

impl Embedder {
    pub fn load(path: &Path) -> Result<Embedder> {
        if !path.exists() {
            bail!(
                "embedding model not found at {}\n  download it once (310 MB):\n  mkdir -p {} && curl -L -o {} {}",
                path.display(),
                path.parent().unwrap().display(),
                path.display(),
                MODEL_URL
            );
        }
        let be = backend();
        let model = LlamaModel::load_from_file(be, path, &LlamaModelParams::default())
            .with_context(|| format!("llama.cpp could not load {}", path.display()))?;
        let model: &'static LlamaModel = Box::leak(Box::new(model));
        if model.n_embd_out() as usize != DIM {
            bail!("expected a {DIM}-d embedding model, got {}", model.n_embd_out());
        }
        let threads = std::env::var("KBACH_THREADS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| std::thread::available_parallelism().map(|n| n.get() as i32).unwrap_or(4));
        let params = LlamaContextParams::default()
            .with_embeddings(true)
            .with_pooling_type(LlamaPoolingType::Mean)
            .with_n_ctx(NonZeroU32::new(BATCH_TOKENS as u32))
            .with_n_batch(BATCH_TOKENS as u32)
            .with_n_ubatch(BATCH_TOKENS as u32)
            .with_n_seq_max(MAX_SEQS as u32)
            .with_n_threads(threads)
            .with_n_threads_batch(threads);
        let ctx = model.new_context(be, params).context("llama.cpp context")?;
        let meta = std::fs::metadata(path)?;
        let fingerprint = format!(
            "{}|{}B|llama.cpp-{}|mean|maxtok{}|prompts-v1",
            path.file_name().unwrap().to_string_lossy(),
            meta.len(),
            &crate::LLAMA_CPP_COMMIT[..8],
            MAX_TOKENS
        );
        Ok(Embedder { model, ctx, fingerprint })
    }

    fn tokens(&self, text: &str) -> Vec<LlamaToken> {
        // add_special: BOS + EOS, as the HF tokenizer does. Truncate like HF: keep the EOS.
        let mut t = self.model.vocab().tokenize(text.as_bytes(), true, false);
        if t.len() > MAX_TOKENS {
            let eos = *t.last().unwrap();
            t.truncate(MAX_TOKENS - 1);
            t.push(eos);
        }
        t
    }

    pub fn embed_one(&mut self, text: &str) -> Result<Vec<f32>> {
        Ok(self.embed(&[text.to_string()])?.pop().unwrap())
    }

    /// Embeds full model inputs (prompt already applied). Returns unit vectors in input order.
    pub fn embed(&mut self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        let toks: Vec<Vec<LlamaToken>> = texts.iter().map(|t| self.tokens(t)).collect();
        let mut out = vec![Vec::new(); texts.len()];
        let cap = BATCH_TOKENS;
        let mut batch = LlamaBatch::new(cap, MAX_SEQS as i32);
        let mut members: Vec<usize> = Vec::new();
        let mut i = 0;
        while i < toks.len() || !members.is_empty() {
            let fits = i < toks.len()
                && members.len() < MAX_SEQS
                && batch.n_tokens() as usize + toks[i].len() <= cap;
            if fits {
                let seq = members.len() as i32;
                for (pos, tok) in toks[i].iter().enumerate() {
                    batch.add(*tok, pos as i32, &[seq], true)?;
                }
                members.push(i);
                i += 1;
                continue;
            }
            if members.is_empty() {
                bail!("input {i} has {} tokens, more than the batch", toks[i].len());
            }
            self.ctx.clear_kv_cache();
            self.ctx.decode(&mut batch).context("llama.cpp decode")?;
            for (seq, &idx) in members.iter().enumerate() {
                let e = self.ctx.embeddings_seq_ith(seq as i32).map_err(|_| anyhow::anyhow!("no embedding"))?;
                out[idx] = normalize(e);
            }
            batch.clear();
            members.clear();
        }
        Ok(out)
    }
}

pub fn normalize(v: &[f32]) -> Vec<f32> {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
    v.iter().map(|x| x / n).collect()
}

pub fn to_f16_bytes(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| half::f16::from_f32(*x).to_le_bytes()).collect()
}

pub fn from_f16_bytes(b: &[u8], out: &mut Vec<f32>) {
    out.extend(b.chunks_exact(2).map(|c| half::f16::from_le_bytes([c[0], c[1]]).to_f32()));
}
