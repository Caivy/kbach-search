use kbach_core::embed::{model_spec, Embedder, DEFAULT_MODEL_ID};

#[test]
fn onnx_matches_sentence_transformers() {
    let id = std::env::var("KBACH_REF_MODEL").unwrap_or_else(|_| DEFAULT_MODEL_ID.into());
    let spec = model_spec(&id).unwrap();
    let path = spec.default_path();
    if !path.exists() {
        eprintln!("SKIP: model not found at {}", path.display());
        return;
    }
    let refs: Vec<serde_json::Value> = serde_json::from_str(
        &std::env::var("KBACH_REF_FILE")
            .ok()
            .map(|p| std::fs::read_to_string(p).unwrap())
            .unwrap_or_else(|| include_str!("data/ref_vectors.json").to_owned()),
    )
    .expect("ref json");
    let mut e = Embedder::load_spec(&path, true, spec, true).expect("load model");
    let texts: Vec<String> = refs
        .iter()
        .map(|r| r["text"].as_str().unwrap().to_string())
        .collect();
    let batched = e.embed(&texts).unwrap();
    let mut worst = 1.0f32;
    for (r, got) in refs.iter().zip(&batched) {
        let want: Vec<f32> = r["vec"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_f64().unwrap() as f32)
            .collect();
        assert_eq!(got.len(), spec.dim);
        assert_eq!(want.len(), spec.dim);
        let cos: f32 = want.iter().zip(got).map(|(a, b)| a * b).sum();
        let single = e.embed_one(r["text"].as_str().unwrap()).unwrap();
        let cos_single: f32 = want.iter().zip(&single).map(|(a, b)| a * b).sum();
        eprintln!(
            "cos batched={cos:.5} single={cos_single:.5}  {}",
            r["text"].as_str().unwrap()
        );
        worst = worst.min(cos).min(cos_single);
    }
    eprintln!("worst cosine {worst:.5}");
    assert!(worst > 0.99, "worst cosine {worst} < 0.99");
}
