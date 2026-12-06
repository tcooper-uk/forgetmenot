use std::path::Path;

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        // The static ONNX Runtime archive uses CoreFoundation directly.
        println!("cargo:rustc-link-lib=framework=CoreFoundation");
    }

    const MODELS: &str = "scripts/models.tsv";
    println!("cargo:rerun-if-changed={MODELS}");

    for line in include_str!("scripts/models.tsv").lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut fields = line.split_whitespace();
        let asset = fields.next().expect("asset path");
        let repository = fields.next().expect("model repository");
        let revision = fields.next().expect("model revision");
        let path = Path::new(".assets").join(asset);
        println!("cargo:rerun-if-changed={}", path.display());
        assert!(
            path.is_file(),
            "missing {}. Run python3 scripts/setup.py first",
            path.display()
        );
        if asset == "bge/model.safetensors" {
            println!("cargo:rustc-env=BGE_MODEL={repository}");
            println!("cargo:rustc-env=BGE_REVISION={revision}");
        }
    }
}
