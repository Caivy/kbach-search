//! Granite R2 embeddings using IBM's fp32 ONNX model, CLS pooling and unit vectors.
use anyhow::{bail, Context, Result};
use ort::{session::Session, value::Tensor};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use tokenizers::{Tokenizer, TruncationParams};

pub const DIM: usize = 384;
pub const MAX_TOKENS: usize = 512;
pub const MODEL_FILE: &str = "model.onnx";
pub const MODEL_URL: &str = "https://huggingface.co/ibm-granite/granite-embedding-97m-multilingual-r2/resolve/main/onnx/model.onnx";
const TOKENIZER_URL: &str = "https://huggingface.co/ibm-granite/granite-embedding-97m-multilingual-r2/resolve/main/tokenizer.json";

// IBM config_sentence_transformers.json specifies empty query and document prompts.
pub fn query_prompt(q: &str) -> String {
    q.to_owned()
}
pub fn doc_prompt(_title: &str, text: &str) -> String {
    text.to_owned()
}

pub fn default_model_path() -> PathBuf {
    if let Some(p) = std::env::var_os("KBACH_MODEL") {
        return p.into();
    }
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(crate::index::cache_base)
        .join("kbach-search");
    #[cfg(not(windows))]
    let base = crate::index::cache_base();
    base.join("models/granite-r2").join(MODEL_FILE)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Device {
    DirectMl { adapter: String },
    Cpu,
}

pub struct Embedder {
    session: Session,
    tokenizer: Tokenizer,
    pub fingerprint: String,
    pub device: Device,
}

impl Embedder {
    pub fn load(path: &Path) -> Result<Self> {
        Self::load_with_cpu(path, false)
    }

    /// Force CPU even when a DirectML provider is available.
    pub fn load_with_cpu(path: &Path, force_cpu: bool) -> Result<Self> {
        let tokenizer_path = path.with_file_name("tokenizer.json");
        if !path.exists() || !tokenizer_path.exists() {
            bail!("model/tokenizer missing. Download once:\nmkdir -p '{dir}'\ncurl -fL '{MODEL_URL}' -o '{model}'\ncurl -fL '{TOKENIZER_URL}' -o '{tok}'",
                dir=path.parent().context("model parent")?.display(), model=path.display(), tok=tokenizer_path.display());
        }
        let mut tokenizer = Tokenizer::from_file(&tokenizer_path).map_err(anyhow::Error::msg)?;
        tokenizer
            .with_truncation(Some(TruncationParams {
                max_length: MAX_TOKENS,
                ..Default::default()
            }))
            .map_err(anyhow::Error::msg)?;
        tokenizer.with_padding(None);
        let threads = std::env::var("KBACH_THREADS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(4);
        let cpu = || -> Result<Session> {
            Ok(Session::builder()?
                .with_intra_threads(threads)
                .map_err(|e| anyhow::anyhow!("{e}"))?
                .commit_from_file(path)?)
        };
        #[allow(unused_mut)]
        let mut device = Device::Cpu;
        let session;
        #[cfg(all(windows, feature = "directml"))]
        {
            use ort::{ep, session::builder::GraphOptimizationLevel};
            let gpu = if force_cpu {
                None
            } else {
                let load_gpu = || -> Result<Session> {
                    let builder = Session::builder()?
                        .with_parallel_execution(false)
                        .map_err(|e| anyhow::anyhow!("{e}"))?
                        .with_memory_pattern(false)
                        .map_err(|e| anyhow::anyhow!("{e}"))?
                        .with_optimization_level(GraphOptimizationLevel::Level3)
                        .map_err(|e| anyhow::anyhow!("{e}"))?
                        .with_execution_providers([ep::DirectML::default()
                            .with_device_id(0)
                            .build()
                            .error_on_failure()])
                        .map_err(|e| anyhow::anyhow!("{e}"))?;
                    Ok(builder.commit_from_file(path)?)
                };
                load_gpu().ok()
            };
            session = if let Some(s) = gpu {
                device = Device::DirectMl {
                    adapter: "DirectML adapter 0".into(),
                };
                s
            } else {
                cpu()?
            };
        }
        #[cfg(not(all(windows, feature = "directml")))]
        {
            let _ = force_cpu;
            session = cpu()?;
        }
        use std::io::Read;
        fn hash_file(path: &Path) -> Result<String> {
            let mut file = std::fs::File::open(path)?;
            let mut hash = Sha256::new();
            let mut buf = [0u8; 65536];
            loop {
                let n = file.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                hash.update(&buf[..n]);
            }
            Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
        }
        let fingerprint = format!(
            "granite-r2-97m|sha256:{}|tokenizer:{}|cls|l2|dim384|maxtok512|prompts-empty",
            hash_file(path)?,
            hash_file(&tokenizer_path)?
        );
        eprintln!("Meaning device: {device:?}");
        Ok(Self {
            session,
            tokenizer,
            fingerprint,
            device,
        })
    }

    pub fn embed_one(&mut self, text: &str) -> Result<Vec<f32>> {
        self.embed(&[text.to_owned()])?
            .pop()
            .context("missing embedding")
    }

    pub fn embed(&mut self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        // Separate sequences avoid padding waste for long and short passages mixed in one index batch.
        let mut vectors = Vec::with_capacity(texts.len());
        for text in texts {
            let encoding = self
                .tokenizer
                .encode(text.as_str(), true)
                .map_err(anyhow::Error::msg)?;
            let ids: Vec<i64> = encoding.get_ids().iter().map(|&x| i64::from(x)).collect();
            let mask: Vec<i64> = encoding
                .get_attention_mask()
                .iter()
                .map(|&x| i64::from(x))
                .collect();
            let n = ids.len();
            let outputs = self.session.run(ort::inputs![
                "input_ids" => Tensor::from_array(([1usize, n], ids))?,
                "attention_mask" => Tensor::from_array(([1usize, n], mask))?,
            ])?;
            let (shape, data) = outputs[0].try_extract_tensor::<f32>()?;
            anyhow::ensure!(
                shape.last().copied() == Some(DIM as i64) && data.len() >= DIM,
                "unexpected ONNX output shape: {shape:?}"
            );
            vectors.push(normalize(&data[..DIM]));
        }
        Ok(vectors)
    }
}

pub fn normalize(v: &[f32]) -> Vec<f32> {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
    v.iter().map(|x| x / n).collect()
}

pub fn to_f16_bytes(v: &[f32]) -> Vec<u8> {
    v.iter()
        .flat_map(|x| half::f16::from_f32(*x).to_le_bytes())
        .collect()
}

pub fn from_f16_bytes(b: &[u8], out: &mut Vec<f32>) {
    out.extend(
        b.chunks_exact(2)
            .map(|c| half::f16::from_le_bytes([c[0], c[1]]).to_f32()),
    );
}
