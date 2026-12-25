//! Writes the starting corpus of each fuzz target into `corpus/<target>/`, from the conformance
//! fixtures in crates/notcho-protocol/tests/fixtures, so the fuzzer starts from valid inputs.

use std::fs;
use std::io::{Cursor, Write};
use std::path::Path;

use serde_json::{Value, json};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const FIXTURES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../crates/notcho-protocol/tests/fixtures"
);
const CORPUS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/corpus");

fn fixture(name: &str) -> Value {
    let text = fs::read_to_string(format!("{FIXTURES}/{name}")).expect("the fixture is readable");
    serde_json::from_str(&text).expect("the fixture is JSON")
}

fn write(target: &str, seeds: &[Vec<u8>]) {
    let dir = Path::new(CORPUS).join(target);
    fs::create_dir_all(&dir).expect("the corpus folder can be made");
    for (index, seed) in seeds.iter().enumerate() {
        fs::write(dir.join(format!("seed-{index:03}")), seed).expect("the seed can be written");
    }
    println!("{target}: {} seeds", seeds.len());
}

/// Each case's manifest text, built as tests/manifest_corpus.rs builds it.
fn manifests() -> Vec<String> {
    let corpus = fixture("manifest-corpus.json");
    let cases = corpus["cases"].as_array().expect("cases");
    cases
        .iter()
        .map(|case| {
            if let Some(text) = case["text"].as_str() {
                return text.to_owned();
            }
            if let Some(manifest) = case.get("manifest") {
                return manifest.to_string();
            }
            let mut manifest = corpus["base"].clone();
            let fields = manifest.as_object_mut().expect("base is an object");
            if let Some(with) = case["with"].as_object() {
                fields.extend(with.clone());
            }
            for field in case["without"].as_array().into_iter().flatten() {
                fields.remove(field.as_str().expect("without lists field names"));
            }
            manifest.to_string()
        })
        .collect()
}

fn zip_of(files: &[(&str, &[u8])], method: CompressionMethod) -> Vec<u8> {
    let options = SimpleFileOptions::default().compression_method(method);
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in files {
        writer.start_file(*name, options).expect("a zip entry");
        writer.write_all(data).expect("the entry's data");
    }
    writer.finish().expect("a zip").into_inner()
}

fn main() {
    let trees: Vec<Value> = fixture("render-corpus.json")
        .as_array()
        .expect("render cases")
        .iter()
        .map(|case| case["tree"].clone())
        .collect();
    write(
        "tree",
        &trees
            .iter()
            .map(|tree| tree.to_string().into_bytes())
            .collect::<Vec<_>>(),
    );

    let manifests = manifests();
    write(
        "manifest",
        &manifests
            .iter()
            .map(|m| m.clone().into_bytes())
            .collect::<Vec<_>>(),
    );

    let mut envelopes = vec![
        json!({ "v": 1, "type": "hello", "payload": { "versions": [1] } }),
        json!({ "v": 1, "id": "1", "type": "dev.load", "payload": { "manifest": {}, "bundle": "" } }),
        json!({ "v": 1, "id": "2", "type": "test.advanceTime", "payload": { "ms": 10 } }),
        json!({ "v": 1, "id": "2", "type": "cancel", "payload": null }),
        json!({ "v": 1, "type": "some.future.type", "payload": {} }),
    ];
    envelopes.extend(trees.iter().map(|tree| {
        json!({ "v": 1, "type": "render.frame", "payload": { "trees": { "expanded": tree } } })
    }));
    let mut seeds: Vec<Vec<u8>> = envelopes
        .iter()
        .map(|e| e.to_string().into_bytes())
        .collect();
    // Inputs that once crashed the target, as written: their numbers' text matters.
    let regressions = fixture("envelope-corpus.json");
    seeds.extend(
        regressions
            .as_array()
            .expect("envelope texts")
            .iter()
            .map(|text| {
                text.as_str()
                    .expect("an envelope's text")
                    .as_bytes()
                    .to_vec()
            }),
    );
    write("envelope", &seeds);

    let manifest = manifests[0].as_bytes();
    let code: &[u8] = b"export default {};";
    let mut packages = Vec::new();
    for method in [CompressionMethod::Stored, CompressionMethod::Deflated] {
        packages.push(zip_of(
            &[("notcho.json", manifest), ("index.js", code)],
            method,
        ));
        packages.push(zip_of(
            &[
                ("notcho.json", manifest),
                ("index.js", code),
                ("index.js.map", b"{}"),
                ("assets/icon.png", b"\x89PNG\r\n\x1a\n"),
            ],
            method,
        ));
    }
    let names = fixture("asset-name-corpus.json");
    for name in ["accept", "refuse"]
        .iter()
        .flat_map(|list| names[list].as_array().expect("names"))
    {
        let name = format!("assets/{}", name.as_str().expect("a name"));
        packages.push(zip_of(
            &[
                ("notcho.json", manifest),
                ("index.js", code),
                (&name, b"\x89PNG"),
            ],
            CompressionMethod::Stored,
        ));
    }
    write("package", &packages);
}
