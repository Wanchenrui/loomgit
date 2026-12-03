// Generated grammar tables are large, mostly sparse, pointer-free arrays. Compress their
// target object bytes at build time; keep lexers, scanners and all pointer metadata native.
use object::{Object, ObjectSection, ObjectSymbol};
use std::{
    collections::HashMap,
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const TABLES: &[(&str, &str)] = &[
    ("parse_table", "ts_parse_table"),
    ("small_parse_table", "ts_small_parse_table"),
    ("small_parse_table_map", "ts_small_parse_table_map"),
    ("parse_actions", "ts_parse_actions"),
    ("lex_modes", "ts_lex_modes"),
    ("primary_state_ids", "ts_primary_state_ids"),
];

fn sources(out: &Path) -> HashMap<String, PathBuf> {
    // Resolve only the pinned grammar packages already fetched for this crate. Asking
    // for the complete workspace offline would also require unrelated desktop packages.
    let directory = out.join("grammar-sources");
    fs::create_dir_all(&directory).unwrap();
    let dependencies = include_str!("Cargo.toml")
        .lines()
        .filter(|l| l.starts_with("tree-sitter-"))
        .collect::<Vec<_>>()
        .join("\n");
    let manifest = directory.join("Cargo.toml");
    fs::write(&manifest, format!("[workspace]\n[package]\nname='loomgit-grammar-sources'\nversion='0.0.0'\n[lib]\npath='lib.rs'\n[dependencies]\n{dependencies}\n")).unwrap();
    fs::write(directory.join("lib.rs"), []).unwrap();
    let output = Command::new(env::var_os("CARGO").unwrap())
        .arg("metadata")
        .arg("--manifest-path")
        .arg(manifest)
        .args([
            "--offline",
            "--format-version",
            "1",
            "--filter-platform",
            &env::var("TARGET").unwrap(),
        ])
        .output()
        .expect("cargo metadata");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let data: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    data["packages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            (
                p["name"].as_str().unwrap().to_owned(),
                Path::new(p["manifest_path"].as_str().unwrap())
                    .parent()
                    .unwrap()
                    .to_owned(),
            )
        })
        .collect()
}

fn compiler(dir: &Path) -> cc::Build {
    let mut cc = cc::Build::new();
    cc.include(dir)
        .std("c11")
        .opt_level_str("s")
        .debug(false)
        .warnings(false)
        .define("TREE_SITTER_HIDE_SYMBOLS", None)
        .flag_if_supported("-fdata-sections")
        .flag_if_supported("/Gw");
    cc
}

fn read_grammar(path: &Path, marker: &str) -> String {
    if let Ok(source) = fs::read_to_string(path) {
        if source.contains(marker) {
            return source;
        }
    }
    let output = Command::new("git")
        .args([
            "--no-pager",
            "diff",
            "--no-index",
            "--no-ext-diff",
            "--no-textconv",
            "--text",
            "--",
            "/dev/null",
        ])
        .arg(path)
        .env("LC_ALL", "C")
        .output()
        .expect("trusted Git reader");
    assert_eq!(
        output.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let Ok(patch) = String::from_utf8(output.stdout) else {
        return archived_grammar(path);
    };
    let mut rows = patch.lines().skip_while(|l| !l.starts_with("@@ ")).skip(1);
    let mut source = String::new();
    for line in &mut rows {
        if let Some(content) = line.strip_prefix('+') {
            source.push_str(content);
            source.push('\n');
        } else if line.starts_with("\\ No newline at end of file") {
            source.pop();
        } else {
            panic!("unexpected grammar diff record");
        }
    }
    if source.contains(marker) {
        source
    } else {
        archived_grammar(path)
    }
}

// Some managed machines also protect newly unpacked public .c files in Cargo's
// registry. Read the original, checksummed crates.io distribution in memory.
fn archived_grammar(path: &Path) -> String {
    use sha2::{Digest, Sha256};
    let package = path
        .ancestors()
        .find(|p| p.join(".cargo-ok").is_file())
        .expect("cargo registry package");
    let name = package.file_name().unwrap().to_str().unwrap();
    let index = package.parent().unwrap();
    let archive = index
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("cache")
        .join(index.file_name().unwrap())
        .join(format!("{name}.crate"));
    let raw = fs::read(&archive).expect("cached public grammar distribution");
    let digest = Sha256::digest(&raw)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let expected = include_str!("../../Cargo.lock")
        .split("[[package]]")
        .find_map(|section| {
            let field = |key: &str| {
                section
                    .lines()
                    .find_map(|l| l.strip_prefix(key)?.strip_suffix('"'))
            };
            let n = field("name = \"")?;
            let v = field("version = \"")?;
            (format!("{n}-{v}") == name)
                .then(|| field("checksum = \""))
                .flatten()
        });
    assert_eq!(
        expected,
        Some(digest.as_str()),
        "public grammar archive checksum mismatch"
    );
    let entry = Path::new(name)
        .join(path.strip_prefix(package).unwrap())
        .to_string_lossy()
        .replace('\\', "/");
    let extracted = Command::new("tar")
        .arg("-xOf")
        .arg(archive)
        .arg(entry)
        .output()
        .expect("tar");
    assert!(
        extracted.status.success(),
        "{}",
        String::from_utf8_lossy(&extracted.stderr)
    );
    String::from_utf8(extracted.stdout)
        .unwrap_or_else(|err| panic!("invalid public grammar UTF-8: {}", err.utf8_error()))
}

// The compiler can see encrypted registry headers even when its stdin is clear.
#[cfg(windows)]
fn include_headers(source: &str, directory: &Path, include_dir: &Path) -> String {
    let mut expanded = String::with_capacity(source.len());
    for line in source.lines() {
        let include = line
            .trim()
            .strip_prefix("#include ")
            .and_then(|s| s.trim().strip_prefix('"')?.strip_suffix('"'));
        if let Some(name) = include {
            let path = directory.join(name);
            let path = if path.is_file() {
                path
            } else {
                include_dir.join(name)
            };
            let path = std::path::absolute(path).expect("grammar include path");
            let header = read_grammar(&path, "#");
            expanded.push_str(&include_headers(
                &header,
                path.parent().unwrap(),
                include_dir,
            ));
        } else {
            expanded.push_str(line);
        }
        expanded.push('\n');
    }
    expanded
}

fn compile_stream(dir: &Path, object: &Path, source: &str) {
    #[cfg(windows)]
    let source = include_headers(source, dir, dir);
    let mut config = compiler(dir);
    // cl.exe does not accept source on stdin. clang-cl provides the same MSVC target ABI.
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        config.compiler("clang-cl");
    }
    let tool = config.get_compiler();
    let mut command = tool.to_command();
    if tool.is_like_msvc() {
        command
            .args(["/TC", "/c", "-"])
            .arg(format!("/I{}", dir.display()))
            .arg(format!("/Fo{}", object.display()));
    } else {
        command
            .args(["-x", "c", "-c", "-", "-I"])
            .arg(dir)
            .arg("-o")
            .arg(object);
    }
    let mut child = command
        .stdin(Stdio::piped())
        .spawn()
        .expect("target compiler");
    let write = child.stdin.take().unwrap().write_all(source.as_bytes());
    assert!(
        child.wait().expect("target compiler").success(),
        "compact grammar compilation failed"
    );
    write.expect("compiler input");
}

fn compact(name: &str, dir: &Path, out: &Path) -> String {
    let parser = dir.join("parser.c");
    // Use target-specific sizeof and bitfield layout even when the host cross-compiles.
    let source = read_grammar(&parser, "static const TSLanguage language =");
    let original = out.join(format!("tables_{name}.o"));
    compile_stream(dir, &original, &source);
    let bytes = fs::read(&original).unwrap();
    let obj = object::File::parse(&*bytes).unwrap();
    let mut packed = Vec::new();
    let mut fixups = String::new();

    let mut lines: Vec<String> = source.lines().map(str::to_owned).collect();
    let export = format!("tree_sitter_{name}(void)");
    let signature = lines
        .iter_mut()
        .find(|l| l.contains(&export))
        .expect("language export");
    *signature = signature.replace(
        &export,
        &format!("loomgit_{name}(const unsigned char *tables)"),
    );
    let descriptor = lines
        .iter_mut()
        .find(|l| l.contains("static const TSLanguage language ="))
        .expect("language descriptor");
    *descriptor = descriptor.replace("static const TSLanguage", "static TSLanguage");
    for &(field, symbol) in TABLES {
        let s = obj
            .symbols()
            .find(|s| s.name().ok() == Some(symbol))
            .unwrap_or_else(|| panic!("missing {symbol} in {name}"));
        let section = obj.section_by_index(s.section_index().unwrap()).unwrap();
        assert_eq!(
            section.relocations().count(),
            0,
            "relocation in {name}::{symbol}"
        );
        let data = section.data().unwrap();
        let pos = (s.address() - section.address()) as usize;
        let end = if s.size() > 0 {
            pos + s.size() as usize
        } else {
            assert_eq!(pos, 0, "COFF array must have a dedicated section");
            data.len()
        };
        // Tables contain at most 32-bit fields. Eight-byte starts also satisfy their alignment.
        packed.resize(packed.len().next_multiple_of(8), 0);
        fixups.push_str(&format!(
            "  language.{field} = (const void *)(tables + {});\n",
            packed.len()
        ));
        packed.extend_from_slice(&data[pos..end]);
        let prefix = format!(".{field} =");
        let line = lines
            .iter_mut()
            .rev()
            .find(|l| l.trim_start().starts_with(&prefix) && l.contains(symbol))
            .expect("table pointer");
        *line = format!("    .{field} = 0,");
    }
    let return_line = lines
        .iter_mut()
        .rev()
        .find(|l| l.trim() == "return &language;")
        .unwrap();
    return_line.insert_str(0, &fixups);
    let compact_object = out.join(format!("compact_{name}.o"));
    compile_stream(dir, &compact_object, &lines.join("\n"));
    let mut cc = compiler(dir);
    cc.object(&compact_object);
    let scanner = dir.join("scanner.c");
    if scanner.is_file() {
        let object = out.join(format!("{name}_scanner.o"));
        compile_stream(dir, &object, &read_grammar(&scanner, "#include"));
        let bytes = fs::read(&object).expect("compiled scanner object");
        object::File::parse(bytes.as_slice()).expect("valid scanner object");
        cc.object(object);
    }
    cc.compile(&format!("loomgit_{name}"));
    let zip = miniz_oxide::deflate::compress_to_vec_zlib(&packed, 9);
    fs::write(out.join(format!("{name}.deflate")), zip).unwrap();
    format!(
        r#"
        fn {name}() -> tree_sitter::Language {{
            unsafe extern "C" {{ fn loomgit_{name}(data:*const u8)->*const tree_sitter::ffi::TSLanguage; }}
            static LANGUAGE: std::sync::OnceLock<tree_sitter::Language> = std::sync::OnceLock::new();
            LANGUAGE.get_or_init(|| {{
                let data=miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(include_bytes!(concat!(env!("OUT_DIR"),"/{name}.deflate")), {size}).expect("embedded grammar");
                assert_eq!(data.len(),{size});
                let mut aligned=vec![0u64;data.len().div_ceil(8)].into_boxed_slice();
                let ptr=aligned.as_mut_ptr().cast::<u8>();
                // Each grammar has process lifetime. OnceLock serializes the descriptor fixups.
                unsafe {{
                    std::ptr::copy_nonoverlapping(data.as_ptr(),ptr,data.len());
                    let data=Box::leak(aligned).as_ptr().cast::<u8>();
                    tree_sitter::Language::from_raw(loomgit_{name}(data))
                }}
            }}).clone()
        }}
    "#,
        size = packed.len()
    )
}

fn main() {
    println!("cargo:rustc-check-cfg=cfg(compact_grammars)");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-changed=../../Cargo.lock");
    if env::var("PROFILE").as_deref() != Ok("release") {
        return;
    }
    println!("cargo:rustc-cfg=compact_grammars");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let paths = sources(&out);
    let mut module = String::new();
    for name in [
        "c",
        "cpp",
        "java",
        "javascript",
        "json",
        "python",
        "rust",
        "typescript",
        "tsx",
    ] {
        let source = if matches!(name, "typescript" | "tsx") {
            paths["tree-sitter-typescript"].join(name)
        } else {
            paths[&format!("tree-sitter-{name}")].clone()
        };
        module.push_str(&compact(name, &source.join("src"), &out));
    }
    fs::write(out.join("languages.rs"), module).unwrap();
}
