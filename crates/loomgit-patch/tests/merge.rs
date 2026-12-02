use loomgit_patch::{merge::magic_wand, BOM, GB18030, GBK, SHIFT_JIS, UTF_8};

#[test]
fn c_keeps_original_encoded_comment_bytes_and_joins_includes() {
    for (codec, comment) in [
        (GBK, "电流采样"),
        (GB18030, "电流𠀀"),
        (SHIFT_JIS, "電流計測"),
    ] {
        let base = format!("#include <a.h>\r\n/* {comment} */\r\nint first(void) {{ return 1; }}\r\nint second(void) {{ return 2; }}");
        let ours = base
            .replace("<a.h>", "<a.h>\r\n#include <b.h>")
            .replace("return 1", "return 3");
        let theirs = base
            .replace("<a.h>", "<a.h>\r\n#include <c.h>")
            .replace("return 2", "return 4");
        let expected = ours
            .replace("<b.h>", "<b.h>\r\n#include <c.h>")
            .replace("return 2", "return 4");
        assert_eq!(
            magic_wand(
                "driver.c",
                &codec.encode(&base).0,
                &codec.encode(&ours).0,
                &codec.encode(&theirs).0,
                codec
            )
            .unwrap(),
            codec.encode(&expected).0.as_ref()
        );
    }
}

#[test]
fn java_merges_sibling_methods_and_imports() {
    let base =
        "package test;\nclass Example {\n    int a() { return 1; }\n    int b() { return 2; }\n}\n";
    let ours = base
        .replace("class", "import java.time.Clock;\nclass")
        .replace("return 1", "return 3");
    let theirs = base
        .replace("class", "import java.io.File;\nclass")
        .replace("return 2", "return 4");
    let expected = ours
        .replace("class", "import java.io.File;\nclass")
        .replace("return 2", "return 4");
    assert_eq!(
        magic_wand(
            "Example.java",
            base.as_bytes(),
            ours.as_bytes(),
            theirs.as_bytes(),
            UTF_8
        )
        .unwrap(),
        expected.as_bytes()
    );
}

#[test]
fn typescript_rejects_overlap_and_syntax_damage() {
    let base = "export function a() { return 1 }\nexport function b() { return 2 }\n";
    let ours = base.replace("return 1", "return 3");
    let theirs = base.replace("return 2", "return 4");
    let bom = |s: &str| [BOM, s.as_bytes()].concat();
    assert_eq!(
        magic_wand("ui.ts", &bom(base), &bom(&ours), &bom(&theirs), UTF_8).unwrap(),
        bom(&ours.replace("return 2", "return 4"))
    );
    assert!(magic_wand(
        "ui.ts",
        base.as_bytes(),
        ours.as_bytes(),
        base.replace("return 1", "return 4").as_bytes(),
        UTF_8
    )
    .is_none());
    assert!(magic_wand(
        "ui.ts",
        base.as_bytes(),
        ours.as_bytes(),
        b"export function (",
        UTF_8
    )
    .is_none());
}

#[test]
fn add_delete_and_remaining_language_parsers() {
    let base = b"fn old() {}\nfn keep() {}\n";
    let ours = b"fn new() {}\nfn keep() {}\n";
    let theirs = b"fn old() {}\nfn keep() { println!(\"hello\"); }\n";
    assert_eq!(
        magic_wand("lib.rs", base, ours, theirs, UTF_8).unwrap(),
        b"fn new() {}\nfn keep() { println!(\"hello\"); }\n"
    );
    let base = b"fn a() {}\n";
    assert_eq!(
        magic_wand(
            "lib.rs",
            base,
            b"fn a() {}\nfn b() {}\n",
            b"fn a() {}\nfn c() {}\n",
            UTF_8
        )
        .unwrap(),
        b"fn a() {}\nfn b() {}\nfn c() {}\n"
    );
    for (path, code) in [
        ("a.cpp", "class A {};"),
        ("a.tsx", "const a = <div/>;"),
        ("a.jsx", "const a = <div/>;"),
        ("a.py", "def f():\n    return 1\n"),
        ("a.json", "{\"a\":1}"),
    ] {
        assert_eq!(
            magic_wand(
                path,
                code.as_bytes(),
                code.as_bytes(),
                code.as_bytes(),
                UTF_8
            )
            .unwrap(),
            code.as_bytes()
        );
    }
}

#[test]
fn ambiguous_bindings_side_effect_imports_and_conflicting_orders_stay_manual() {
    let base = "export function f() {}\n";
    for (o, t) in [
        ("import './configure';\n", "import './run';\n"),
        (
            "import { a as shared } from './a';\n",
            "import { b as shared } from './b';\n",
        ),
        ("export const x = 1;\n", "export function x() {}\n"),
        (
            "export function a() {}\nexport function b() {}\n",
            "export function b() {}\nexport function a() {}\n",
        ),
    ] {
        assert!(
            magic_wand(
                "mod.ts",
                base.as_bytes(),
                format!("{o}{base}").as_bytes(),
                format!("{t}{base}").as_bytes(),
                UTF_8
            )
            .is_none(),
            "{o:?} + {t:?}"
        );
    }
    let ours = "import { x } from './x';\nexport function f() {}\n";
    let theirs = "import { y } from './y';\nexport function f() {}\n";
    assert!(magic_wand(
        "mod.ts",
        base.as_bytes(),
        ours.as_bytes(),
        theirs.as_bytes(),
        UTF_8
    )
    .is_some());
}

#[test]
fn structured_container_members_merge_without_touching_separators() {
    for (path, base) in [
        ("driver.c", "enum Mode { A=11, B=22 };\n"),
        ("data.json", "{\"group\": {\"a\":11, \"b\":22}}\n"),
        ("mod.rs", "struct X { a: [u8;11], b: [u8;22] }\n"),
        (
            "mod.py",
            "class C:\n    def a(self): return 11\n    def b(self): return 22\n",
        ),
    ] {
        let ours = base.replace("11", "12");
        let theirs = base.replace("22", "23");
        assert_eq!(
            magic_wand(
                path,
                base.as_bytes(),
                ours.as_bytes(),
                theirs.as_bytes(),
                UTF_8
            )
            .as_deref(),
            Some(ours.replace("22", "23").as_bytes()),
            "{path}"
        );
    }
}
