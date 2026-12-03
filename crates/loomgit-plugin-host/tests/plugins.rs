use loomgit_plugin_host::{forge_request, inspect_diff, list, matches_path, recipe, toggle};
use serde_json::{json, Value};
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};
use tempfile::TempDir;

fn inspect(state: &Path, repo: &Path, name: &str, before: &[u8], after: &[u8]) -> Value {
    inspect_diff(state, repo, name, before, after)
        .unwrap()
        .unwrap()
}

fn changes(diff: &Value) -> Vec<&Value> {
    diff["groups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|g| g["changes"].as_array().unwrap())
        .collect()
}

#[test]
fn embedded_ioc_shuffle_preserves_raw_text_and_only_reports_real_changes() {
    let (state, repo) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let mut lines = (0..321)
        .map(|i| format!("TIM1.Channel{i}=Disabled"))
        .collect::<Vec<_>>();
    lines.extend(["PA10.Signal=USART1_RX".into(), "RCC.PLLN=48".into()]);
    let before = lines.join("\r\n");
    lines.reverse();
    lines[0] = "RCC.PLLN=64".into();
    lines[1] = "PA10.Signal=GPIO_Input".into();
    let after = lines.join("\n");
    let diff = inspect(
        state.path(),
        repo.path(),
        "controller.IOC",
        before.as_bytes(),
        after.as_bytes(),
    );
    let entries = changes(&diff);
    assert_eq!(entries.len(), 2);
    assert!(entries
        .iter()
        .any(|e| e["key"] == "RCC.PLLN" && e["old"] == "48" && e["new"] == "64"));
    assert!(entries
        .iter()
        .any(|e| e["key"] == "PA10.Signal" && e["new"] == "GPIO_Input"));
    assert_eq!(diff["rawBefore"], before);
    assert_eq!(diff["rawAfter"], after);
    let text = diff["normalizedBefore"].as_str().unwrap();
    assert!(text.find("Channel9=").unwrap() < text.find("Channel10=").unwrap());
    toggle(
        state.path(),
        repo.path(),
        "loomgit.embedded-diff",
        Some(false),
        None,
    )
    .unwrap();
    assert!(!matches_path(state.path(), repo.path(), "controller.ioc").unwrap());
}

#[test]
fn xml_shuffle_and_additions_across_all_encodings() {
    let (state, repo) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    for name in [".cproject", "device.scfg"] {
        for encoding in ["UTF-8", "UTF-8-BOM", "GBK", "Shift-JIS"] {
            let declaration = if encoding == "UTF-8-BOM" {
                "UTF-8"
            } else {
                encoding
            };
            let header = format!("<?xml version=\"1.0\" encoding=\"{declaration}\"?>");
            let title = if encoding == "Shift-JIS" {
                "設定"
            } else {
                "调试"
            };
            let macros = |extra: &str| {
                format!(
                    r#"<option valueType="definedSymbols" id="defs"><listOptionValue value="MCU"/>{extra}</option>"#
                )
            };
            let includes = |extra: &str| {
                format!(
                    r#"<option id="inc" valueType="includePath">{extra}<listOptionValue value="Include"/></option>"#
                )
            };
            let xml = |a: String, b: String| {
                format!(
                    r#"{header}<configuration name="{title}"><tool name="arm">{a}{b}</tool></configuration>"#
                )
            };
            let encode = |s: String| {
                if encoding == "UTF-8-BOM" {
                    return [b"\xef\xbb\xbf".as_slice(), s.as_bytes()].concat();
                }
                let enc = loomgit_patch::encoding(&[], Some(encoding)).unwrap();
                let (bytes, _, lossy) = enc.encode(&s);
                assert!(!lossy);
                bytes.into_owned()
            };
            let old = encode(xml(macros(""), includes("")));
            let reordered = encode(xml(includes(""), macros("")));
            let pure = inspect(state.path(), repo.path(), name, &old, &reordered);
            assert!(changes(&pure).is_empty());
            assert_eq!(pure["normalizedBefore"], pure["normalizedAfter"]);
            let new = encode(xml(
                includes(r#"<listOptionValue value="Drivers"/>"#),
                macros(r#"<listOptionValue value="USE_HAL"/>"#),
            ));
            let diff = inspect(state.path(), repo.path(), name, &old, &new);
            let entries = changes(&diff);
            assert_eq!(entries.len(), 2, "{name} {encoding}");
            assert!(entries.iter().all(|e| e["kind"] == "added"));
            assert!(entries
                .iter()
                .any(|e| e["new"].as_str().unwrap().contains("Drivers")));
            assert!(entries
                .iter()
                .any(|e| e["new"].as_str().unwrap().contains("USE_HAL")));
            assert!(diff["rawBefore"].as_str().unwrap().contains(title));
        }
    }
}

#[test]
fn project_and_keil_align_named_children_and_sets() {
    let (state, repo) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let project = |a, b| {
        format!("<projectDescription><name>P</name><natures><nature>{a}</nature><nature>{b}</nature></natures></projectDescription>")
    };
    assert!(changes(&inspect(
        state.path(),
        repo.path(),
        ".project",
        project("java", "cpp").as_bytes(),
        project("cpp", "java").as_bytes()
    ))
    .is_empty());
    let keil = |a, b| {
        format!("<Project><Targets><Target><TargetName>Debug</TargetName><Define>{a},{b}</Define></Target></Targets></Project>")
    };
    assert!(changes(&inspect(
        state.path(),
        repo.path(),
        "arm.uvprojx",
        keil("DEBUG", "MCU").as_bytes(),
        keil("MCU", "DEBUG").as_bytes()
    ))
    .is_empty());
}

#[test]
fn declarative_manifests_expose_only_declared_capabilities() {
    let (state, repo) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let dir = repo.path().join(".loomgit");
    fs::create_dir(&dir).unwrap();
    fs::write(
        dir.join("plugins.toml"),
        r#"
[[plugins]]
id = "board"
name = "Board"
capabilities = ["diff.structured"]
patterns = ["*.board"]
[plugins.rules]
ignore = ["^stamp$"]
groups = [{name = "Clocks", pattern = "^clock"}]

[[plugins]]
id = "steps"
name = "Recipe"
capabilities = ["recipe.provider"]
recipe = { steps = ["status"] }
"#,
    )
    .unwrap();
    let global = state.path().join("plugins/team");
    fs::create_dir_all(&global).unwrap();
    fs::write(global.join("plugin.json"),json!({"id":"team","name":"Team settings","patterns":["*.ini"],"capabilities":["diff.structured"]}).to_string()).unwrap();
    assert_eq!(
        list(state.path(), repo.path())
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        4
    );
    let diff = inspect(
        state.path(),
        repo.path(),
        "f.board",
        b"clock=24\nstamp=1",
        b"stamp=2\nclock=32",
    );
    assert_eq!(changes(&diff).len(), 1);
    assert_eq!(diff["groups"][0]["name"], "Clocks");
    assert_eq!(
        recipe(state.path(), repo.path(), "steps", &Value::Null).unwrap(),
        json!({"steps":["status"]})
    );
    assert!(forge_request(state.path(), repo.path(), "steps", &Value::Null).is_err());
}

fn guest(body: &str, import: &str) -> Vec<u8> {
    wat::parse_str(format!(
        r#"(module {import}
        (memory (export "memory") 1)
        (func (export "alloc") (param i32) (result i32) (i32.const 64))
        (func (export "normalize_diff") (param i32 i32) (result i64) {body} (i64.const 2))
        (data (i32.const 0) "[]"))"#
    ))
    .unwrap()
}

#[test]
fn repository_trust_is_pinned_to_bytes_and_faults_are_isolated() {
    let (state, repo) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let dir = repo.path().join(".loomgit");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("plugins.json"),json!({"id":"fixture","name":"Fixture","trusted":true,"capabilities":["diff.structured"],"patterns":["*.fixture"],"wasm":"test.wasm"}).to_string()).unwrap();
    let wasm = dir.join("test.wasm");
    for (body, import, error) in [
        ("(loop $busy (br $busy))", "", "fuel"),
        ("(drop (memory.grow (i32.const 257)))", "", "grow"),
        ("(drop (i32.load (i32.const 65536)))", "", "bound"),
        ("", r#"(import "clock" "now" (func))"#, "导入"),
    ] {
        fs::write(&wasm, guest(body, import)).unwrap();
        assert_eq!(
            list(state.path(), repo.path()).unwrap()[1]["trusted"],
            false
        );
        assert!(!matches_path(state.path(), repo.path(), "a.fixture").unwrap());
        toggle(state.path(), repo.path(), "fixture", None, Some(true)).unwrap();
        let start = Instant::now();
        let message = inspect_diff(state.path(), repo.path(), "a.fixture", b"", b"").unwrap_err();
        let elapsed = start.elapsed();
        eprintln!("sandbox {error}: {elapsed:?} {message}");
        assert!(message.to_lowercase().contains(error), "{message}");
        if error == "fuel" {
            assert!(elapsed < Duration::from_millis(100));
        }
        let safe = inspect(
            state.path(),
            repo.path(),
            "a.ioc",
            b"PA0.Signal=A",
            b"PA0.Signal=B",
        );
        assert_eq!(changes(&safe).len(), 1);
    }
}
