"""Measure the linked plugin host against the same release configuration without plugins."""
import argparse
import difflib
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess

SOURCE = "crates/loomgit-plugin-host/src/lib.rs"
# Keep the daemon calls and Forge code in both binaries. These six neutral
# responses remove only the plugin host, its code, tables and embedded guest.
BASELINE = """use serde_json::Value;
use std::path::Path;
type Result<T> = std::result::Result<T, String>;
pub fn assistant(_: &Path, _: &loomgit_core::Repository, _: &str, _: &Value) -> Result<Value> { Ok(Value::Null) }
pub fn list(_: &Path, _: &Path) -> Result<Value> { Ok(Value::Null) }
pub fn toggle(_: &Path, _: &Path, _: &str, _: Option<bool>, _: Option<bool>) -> Result<Value> { Ok(Value::Null) }
pub fn matches_path(_: &Path, _: &Path, _: &str) -> Result<bool> { Ok(false) }
pub fn inspect_diff(_: &Path, _: &Path, _: &str, _: &[u8], _: &[u8]) -> Result<Option<Value>> { Ok(None) }
pub fn recipe(_: &Path, _: &Path, _: &str, _: &Value) -> Result<Value> { Ok(Value::Null) }
pub fn forge_request(_: &Path, _: &Path, _: &str, _: &Value) -> Result<(Vec<String>,Value)> { Ok((Vec::new(), Value::Null)) }
"""


def artifact(path):
    data = path.read_bytes()
    return {"bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("daemon", type=Path)
    parser.add_argument("copy", type=Path)
    parser.add_argument("report", type=Path)
    parser.add_argument("--windows", action="store_true", help="use the native Windows GNU release configuration")
    args = parser.parse_args()
    target = "x86_64-pc-windows-gnu" if args.windows else "x86_64-unknown-linux-musl"
    cargo_target = [] if args.windows else ["--target", target]
    flags_key = "RUSTFLAGS" if args.windows else "CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_RUSTFLAGS"
    shutil.copy2(args.daemon, args.copy)
    subprocess.run(["git", "diff", "--exit-code", "HEAD", "--", SOURCE], check=True)
    original = subprocess.check_output(["git", "show", f"HEAD:{SOURCE}"]).decode()
    diff = "".join(difflib.unified_diff(original.splitlines(True), BASELINE.splitlines(True),
                                        fromfile=f"a/{SOURCE}", tofile=f"b/{SOURCE}")).encode()
    subprocess.run(["git", "apply", "--check", "-"], input=diff, check=True)
    subprocess.run(["git", "apply", "-"], input=diff, check=True)
    try:
        subprocess.run(["git", "apply", "--check", "--reverse", "-"], input=diff, check=True)
        subprocess.run(["cargo", "build", "--release", "--locked", "-p", "loomgit-daemon",
                        *cargo_target], check=True)
        full = artifact(args.copy)
        baseline = artifact(args.daemon)
        report = {"source": subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip(),
                  "rustc": subprocess.check_output(["rustc", "--version"], text=True).strip(),
                  "target": target, "flags": os.environ[flags_key],
                  "full": full, "withoutPluginHost": baseline,
                  "incrementBytes": full["bytes"] - baseline["bytes"]}
        args.report.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
        print(json.dumps(report))
    finally:
        subprocess.run(["git", "apply", "--reverse", "-"], input=diff, check=True)
        subprocess.run(["git", "diff", "--exit-code", "HEAD", "--", SOURCE], check=True)
        shutil.copy2(args.copy, args.daemon)


if __name__ == "__main__":
    main()
