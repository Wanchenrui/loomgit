use std::{env, fs, path::PathBuf};

fn main() {
    const GUEST: &[u8] = include_bytes!("../../packages/plugin-embedded-diff/embedded-diff.wasm");
    let compressed = miniz_oxide::deflate::compress_to_vec_zlib(GUEST, 9);
    let mut record = b"LoomGit embedded-diff\x00".to_vec();
    record.extend_from_slice(&(GUEST.len() as u32).to_le_bytes());
    record.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
    record.extend(compressed);
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("embedded-diff.deflate"),
        record,
    )
    .expect("write bundled plugin");
    println!("cargo:rerun-if-changed=../../packages/plugin-embedded-diff/embedded-diff.wasm");
}
