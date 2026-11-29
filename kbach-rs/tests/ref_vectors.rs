//! Gate for the llama.cpp embedder: cosine >= 0.99 against vectors from the Python sentence-transformers
//! gemma model (scripts/make_ref_vectors.py). Skips (passes with a note) when the GGUF is not downloaded.

use kbach_rs::embed::{default_model_path, Embedder};

#[test]
fn llama_cpp_matches_sentence_transformers() {
    let path = default_model_path();
    if !path.exists() {
        eprintln!("SKIP: model not found at {}", path.display());
        return;
    }
    let refs: Vec<serde_json::Value> =
        serde_json::from_str(include_str!("data/ref_vectors.json")).expect("ref json");
    let mut e = Embedder::load(&path).expect("load model");
    let texts: Vec<String> = refs.iter().map(|r| r["text"].as_str().unwrap().to_string()).collect();
    let batched = e.embed(&texts).unwrap();
    let mut worst = 1.0f32;
    for (r, got) in refs.iter().zip(&batched) {
        let want: Vec<f32> = r["vec"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap() as f32).collect();
        let cos: f32 = want.iter().zip(got).map(|(a, b)| a * b).sum();
        let single = e.embed_one(r["text"].as_str().unwrap()).unwrap();
        let cos_single: f32 = want.iter().zip(&single).map(|(a, b)| a * b).sum();
        eprintln!("cos batched={cos:.5} single={cos_single:.5}  {}", r["text"].as_str().unwrap());
        worst = worst.min(cos).min(cos_single);
    }
    eprintln!("worst cosine {worst:.5}");
    assert!(worst >= 0.99, "worst cosine {worst} < 0.99");
}
