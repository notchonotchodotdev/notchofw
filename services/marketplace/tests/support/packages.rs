//! Plugin packages for upload tests: a manifest, zipped, signed or not.

use std::io::{Cursor, Write};

use notcho_core::package::read_package_file_and_signature;
use notcho_core::signature::{DeveloperKey, Rotation, sign};
use serde_json::{Value, json};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

/// The developer key `n`.
pub fn key(n: u8) -> DeveloperKey {
    DeveloperKey::from_seed([n; 32])
}

/// A valid manifest for `id` at `version`.
pub fn manifest(id: &str, version: &str) -> Value {
    json!({
        "schemaVersion": 1, "id": id, "name": "Focus", "version": version,
        "category": "widget", "presentation": "on-demand",
        "engines": { "notcho": "^1.0.0" }, "build": { "sdk": "1.0.0", "abi": 1 }
    })
}

/// A zip of `files`.
pub fn zip(files: &[(&str, &str)]) -> Vec<u8> {
    let files: Vec<(&str, &[u8])> = files.iter().map(|(n, d)| (*n, d.as_bytes())).collect();
    zip_bytes(&files)
}

/// `manifest`'s package, unsigned.
pub fn unsigned(manifest: &Value) -> Vec<u8> {
    zip(&[
        ("notcho.json", &manifest.to_string()),
        ("index.js", "export default {}"),
    ])
}

/// `manifest`'s package signed by `key`, carrying `rotations`.
pub fn signed_with(manifest: &Value, key: &DeveloperKey, rotations: Vec<Rotation>) -> Vec<u8> {
    signed_code(manifest, "export default {}", key, rotations)
}

/// `manifest`'s package with `code` as `index.js`, signed by `key`, carrying `rotations`.
pub fn signed_code(
    manifest: &Value,
    code: &str,
    key: &DeveloperKey,
    rotations: Vec<Rotation>,
) -> Vec<u8> {
    let bare = zip(&[("notcho.json", &manifest.to_string()), ("index.js", code)]);
    let (package, _) = read_package_file_and_signature(&mut Cursor::new(bare)).unwrap();
    let id = manifest["id"].as_str().unwrap();
    let version = manifest["version"].as_str().unwrap();
    let mut file = sign(&package, id, version, key);
    file.rotations = rotations;
    zip(&[
        ("notcho.json", &manifest.to_string()),
        ("index.js", code),
        ("notcho.sig", &file.to_json()),
    ])
}

/// A zip of `files` given as bytes.
pub fn zip_bytes(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in files {
        writer
            .start_file(*name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(data).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

/// The package of `id` at `version`, signed by `key`.
pub fn signed(id: &str, version: &str, key: &DeveloperKey) -> Vec<u8> {
    signed_with(&manifest(id, version), key, Vec::new())
}
