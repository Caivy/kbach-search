//! Configurable fp32 ONNX embeddings with model-specific prompts and pooling.
use anyhow::{bail, Context, Result};
use ort::{session::Session, value::Tensor};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use tokenizers::{Tokenizer, TruncationParams};

#[derive(Debug, Clone, Copy)]
pub enum Pooling {
    Cls,
    Mean,
}

#[derive(Debug)]
pub struct ModelSpec {
    pub id: &'static str,
    pub repo: &'static str,
    pub onnx: &'static str,
    pub tokenizer: &'static str,
    pub pooling: Pooling,
    pub query: &'static str,
    pub document: &'static str,
    pub dim: usize,
    pub max_tokens: usize,
    pub output: Option<&'static str>,
    pub empty_features: &'static [(&'static str, usize)],
    pub external_data: Option<&'static str>,
}
pub const DEFAULT_MODEL_ID: &str = "granite-r1-107m";
pub static MODELS: &[ModelSpec] = &[
    ModelSpec {
        id: "granite-r1-107m",
        repo: "gety-ai/granite-embedding-107m-multilingual-onnx",
        onnx: "onnx/model.onnx",
        tokenizer: "tokenizer.json",
        pooling: Pooling::Cls,
        query: "{q}",
        document: "{filename}\n{text}",
        dim: 384,
        max_tokens: 512,
        output: None,
        empty_features: &[],
        external_data: None,
    },
    ModelSpec {
        id: "granite-r2-97m",
        repo: "ibm-granite/granite-embedding-97m-multilingual-r2",
        onnx: "onnx/model.onnx",
        tokenizer: "tokenizer.json",
        pooling: Pooling::Cls,
        query: "{q}",
        document: "{filename}\n{text}",
        dim: 384,
        max_tokens: 512,
        output: None,
        empty_features: &[],
        external_data: None,
    },
    ModelSpec {
        id: "granite-r2-311m",
        repo: "ibm-granite/granite-embedding-311m-multilingual-r2",
        onnx: "onnx/model.onnx",
        tokenizer: "tokenizer.json",
        pooling: Pooling::Cls,
        query: "{q}",
        document: "{filename}\n{text}",
        dim: 768,
        max_tokens: 512,
        output: None,
        empty_features: &[],
        external_data: None,
    },
    ModelSpec {
        id: "gemma",
        repo: "onnx-community/embeddinggemma-2-ONNX",
        onnx: "onnx/model.onnx",
        tokenizer: "tokenizer.json",
        pooling: Pooling::Mean,
        query: "task: search result | query: {q}",
        document: "title: {filename} | text: {text}",
        dim: 768,
        max_tokens: 512,
        output: Some("sentence_embedding"),
        empty_features: &[
            ("image_features", 512),
            ("video_features", 512),
            ("audio_features", 512),
        ],
        external_data: Some("model.onnx_data"),
    },
];
pub fn model_spec(id: &str) -> Result<&'static ModelSpec> {
    MODELS
        .iter()
        .find(|s| s.id == id)
        .with_context(|| format!("unknown model id: {id}"))
}
impl ModelSpec {
    pub fn query_prompt(&self, q: &str) -> String {
        self.query.replace("{q}", q)
    }
    pub fn doc_prompt(
        &self,
        filename: &str,
        text: &str,
        filename_only: bool,
        include_filename: bool,
    ) -> String {
        if !include_filename {
            return text.to_owned();
        }
        if filename_only {
            return filename.to_owned();
        }
        self.document
            .replace("{filename}", filename)
            .replace("{text}", text)
    }
    pub fn default_path(&self) -> PathBuf {
        if let Some(p) = std::env::var_os("KBACH_MODEL") {
            return p.into();
        }
        model_cache_base()
            .join("models")
            .join(if self.id == "granite-r2-97m" {
                "granite-r2"
            } else {
                self.id
            })
            .join("model.onnx")
    }
}

pub fn default_model_path() -> PathBuf {
    MODELS[0].default_path()
}

fn model_cache_base() -> PathBuf {
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(crate::index::cache_base)
        .join("kbach-search");
    #[cfg(not(windows))]
    let base = crate::index::cache_base();
    base
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Device {
    DirectMl { adapter: String },
    Cpu,
}

pub struct Embedder {
    pub spec: &'static ModelSpec,
    pub include_filename: bool,
    session: Session,
    tokenizer: Tokenizer,
    pub fingerprint: String,
    pub device: Device,
    model_path: std::path::PathBuf,
    threads: usize,
}

impl Embedder {
    pub fn load(path: &Path) -> Result<Self> {
        Self::load_with_cpu(path, false)
    }

    /// Force CPU even when a DirectML provider is available.
    pub fn load_with_cpu(path: &Path, force_cpu: bool) -> Result<Self> {
        Self::load_spec(path, force_cpu, model_spec(DEFAULT_MODEL_ID)?, true)
    }

    pub fn load_spec(
        path: &Path,
        force_cpu: bool,
        spec: &'static ModelSpec,
        include_filename: bool,
    ) -> Result<Self> {
        let model_url = format!(
            "https://huggingface.co/{}/resolve/main/{}",
            spec.repo, spec.onnx
        );
        let tokenizer_url = format!(
            "https://huggingface.co/{}/resolve/main/{}",
            spec.repo, spec.tokenizer
        );
        let tokenizer_path = path.with_file_name("tokenizer.json");
        if !path.exists() || !tokenizer_path.exists() {
            bail!("model/tokenizer missing. Download once:\nmkdir -p '{dir}'\ncurl -fL '{model_url}' -o '{model}'\ncurl -fL '{tokenizer_url}' -o '{tok}'",
                dir=path.parent().context("model parent")?.display(), model=path.display(), tok=tokenizer_path.display());
        }
        if let Some(file) = spec.external_data {
            let data_path = path.with_file_name(file);
            if !data_path.exists() {
                bail!("external ONNX weights missing. Download: curl -fL 'https://huggingface.co/{}/resolve/main/onnx/{file}' -o '{}'", spec.repo, data_path.display());
            }
        }
        let mut tokenizer = Tokenizer::from_file(&tokenizer_path).map_err(anyhow::Error::msg)?;
        tokenizer
            .with_truncation(Some(TruncationParams {
                max_length: spec.max_tokens,
                ..Default::default()
            }))
            .map_err(anyhow::Error::msg)?;
        tokenizer.with_padding(None);
        let threads = std::env::var("KBACH_THREADS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| {
                std::thread::available_parallelism()
                    .map(usize::from)
                    .unwrap_or(1)
            });
        let cpu = || cpu_session(path, threads);
        #[allow(unused_mut)]
        let mut device = Device::Cpu;
        let session;
        #[cfg(all(windows, feature = "directml"))]
        {
            use ort::{ep, session::builder::GraphOptimizationLevel};
            let (adapter_id, adapter_name) =
                directml_adapter().unwrap_or((0, String::from("Unknown GPU")));
            let gpu = if force_cpu {
                None
            } else {
                let load_gpu = || -> Result<Session> {
                    let mut builder = Session::builder()?
                        .with_parallel_execution(false)
                        .map_err(|e| anyhow::anyhow!("{e}"))?
                        .with_memory_pattern(false)
                        .map_err(|e| anyhow::anyhow!("{e}"))?
                        .with_optimization_level(GraphOptimizationLevel::Level3)
                        .map_err(|e| anyhow::anyhow!("{e}"))?
                        .with_execution_providers([ep::DirectML::default()
                            .with_device_id(adapter_id)
                            .build()
                            .error_on_failure()])
                        .map_err(|e| anyhow::anyhow!("{e}"))?;
                    Ok(builder.commit_from_file(path)?)
                };
                load_gpu().ok()
            };
            session = if let Some(s) = gpu {
                device = Device::DirectMl {
                    adapter: adapter_name,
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
        let external_hash = spec
            .external_data
            .map(|f| hash_file(&path.with_file_name(f)))
            .transpose()?
            .unwrap_or_default();
        let fingerprint = format!(
            "{}|sha256:{}|tokenizer:{}|{:?}|l2|dim{}|maxtok{}|query:{}|document:{}|filename:{}",
            spec.id,
            hash_file(path)?,
            hash_file(&tokenizer_path)?,
            spec.pooling,
            spec.dim,
            spec.max_tokens,
            spec.query,
            spec.document,
            include_filename
        );
        let fingerprint = if external_hash.is_empty() {
            fingerprint
        } else {
            format!("{fingerprint}|external:{external_hash}")
        };
        eprintln!(
            "Meaning device: {device:?}; threads: {threads}; model: {}",
            spec.id
        );
        Ok(Self {
            spec,
            include_filename,
            session,
            tokenizer,
            fingerprint,
            device,
            model_path: path.to_path_buf(),
            threads,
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
            let pooled = match self.run_one(&ids, &mask) {
                Ok(pooled) => pooled,
                // Some GPUs create a DirectML session but fail operators at inference time
                // (seen on a GeForce GT 730). Finish the job on CPU instead of failing the index.
                Err(error) if matches!(self.device, Device::DirectMl { .. }) => {
                    eprintln!("GPU inference failed, switching to CPU: {error:#}");
                    self.session = cpu_session(&self.model_path, self.threads)?;
                    self.device = Device::Cpu;
                    self.run_one(&ids, &mask)?
                }
                Err(error) => return Err(error),
            };
            vectors.push(normalize(&pooled));
        }
        Ok(vectors)
    }

    fn run_one(&mut self, ids: &[i64], mask: &[i64]) -> Result<Vec<f32>> {
        let n = ids.len();
        let mut inputs = ort::inputs![
            "input_ids" => Tensor::from_array(([1usize, n], ids.to_vec()))?,
            "attention_mask" => Tensor::from_array(([1usize, n], mask.to_vec()))?,
        ];
        for &(name, width) in self.spec.empty_features {
            inputs.push((
                name.into(),
                Tensor::<f32>::new(&ort::memory::Allocator::default(), [0usize, width])?.into(),
            ));
        }
        let outputs = self.session.run(inputs)?;
        let output = self
            .spec
            .output
            .map(|name| &outputs[name])
            .unwrap_or(&outputs[0]);
        let (shape, data) = output.try_extract_tensor::<f32>()?;
        anyhow::ensure!(
            shape.last().copied() == Some(self.spec.dim as i64) && data.len() >= self.spec.dim,
            "unexpected ONNX output shape: {shape:?}"
        );
        let dim = self.spec.dim;
        let pooled = if shape.len() == 2 || matches!(self.spec.pooling, Pooling::Cls) {
            data[..dim].to_vec()
        } else {
            let mut mean = vec![0.0; dim];
            for token in data.chunks_exact(dim) {
                for (a, x) in mean.iter_mut().zip(token) {
                    *a += x / n as f32;
                }
            }
            mean
        };
        Ok(pooled)
    }
}

fn cpu_session(path: &Path, threads: usize) -> Result<Session> {
    Ok(Session::builder()?
        .with_intra_threads(threads)
        .map_err(|e| anyhow::anyhow!("{e}"))?
        .commit_from_file(path)?)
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn candidates_keep_filenames_and_apply_their_own_prompts() {
        for spec in MODELS {
            let document = spec.doc_prompt("report.txt", "passage", false, true);
            assert!(document.contains("report.txt") && document.contains("passage"));
            assert_eq!(
                spec.doc_prompt("report.txt", "stem", true, true),
                "report.txt"
            );
            assert_eq!(
                spec.doc_prompt("report.txt", "passage", false, false),
                "passage"
            );
        }
        assert_eq!(MODELS[0].id, DEFAULT_MODEL_ID);
    }
    #[test]
    fn unknown_model_reports_an_error() {
        assert!(model_spec("missing").is_err());
    }
}

/// Select the largest dedicated-memory hardware adapter, retaining its DXGI index
/// because DirectML's device_id uses EnumAdapters1 ordering.
#[cfg(all(windows, feature = "directml"))]
fn directml_adapter() -> Result<(i32, String)> {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1, IDXGIFactory6,
        DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
    };
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1()? };
    use windows::core::Interface;
    let preferred = factory
        .cast::<IDXGIFactory6>()
        .ok()
        .and_then(|f| unsafe {
            f.EnumAdapterByGpuPreference::<IDXGIAdapter1>(0, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE)
                .ok()
        })
        .and_then(|a| unsafe { a.GetDesc1().ok() })
        .map(|d| d.AdapterLuid);
    let mut candidates = Vec::new();
    for index in 0.. {
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(index) }) else {
            break;
        };
        let desc = unsafe { adapter.GetDesc1()? };
        if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
            continue;
        }
        let end = desc
            .Description
            .iter()
            .position(|c| *c == 0)
            .unwrap_or(desc.Description.len());
        candidates.push((
            (
                preferred.is_some_and(|l| {
                    l.HighPart == desc.AdapterLuid.HighPart && l.LowPart == desc.AdapterLuid.LowPart
                }),
                desc.DedicatedVideoMemory,
            ),
            index as i32,
            String::from_utf16_lossy(&desc.Description[..end]),
        ));
    }
    candidates.sort_by_key(|c| std::cmp::Reverse(c.0));
    candidates
        .into_iter()
        .next()
        .map(|(_, i, n)| (i, n))
        .context("no hardware DXGI adapter")
}
