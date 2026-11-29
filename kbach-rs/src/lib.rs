pub mod embed;
pub mod eval;
pub mod extract;
pub mod index;
pub mod live;
pub mod search;
pub mod textnorm;

/// llama.cpp commit vendored by scripts/vendor-llama.sh (part of the embedding fingerprint).
pub const LLAMA_CPP_COMMIT: &str = include_str!("../vendor/llama-cpp-sys-2/LLAMA_CPP_COMMIT");
