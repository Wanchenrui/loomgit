"""Build the optional Wasm guest outside the native Cargo workspace."""
import json
import os
from pathlib import Path
import subprocess
import tomllib
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo


base = Path(__file__).resolve().parent
manifest = tomllib.loads((base / "plugin.toml").read_text(encoding="utf-8"))
version = manifest["version"]
assert version == tomllib.loads((base / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
assert version == json.loads((base / "package.json").read_text(encoding="utf-8"))["version"]
env = os.environ.copy()
flags = env.pop("RUSTFLAGS", "")
if os.name == "nt" and "linker=" in flags and "rust-lld.exe" in flags:
    env["CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER"] = flags.rsplit("linker=", 1)[1].strip()
    env["CARGO_BUILD_RUSTFLAGS"] = "-C link-self-contained=yes"
env["CARGO_TARGET_WASM32V1_NONE_RUSTFLAGS"] = "-C target-cpu=mvp"
env.pop("CARGO_ENCODED_RUSTFLAGS", None)
target = "wasm32v1-none"
directory = Path(env.get("CARGO_TARGET_DIR", base / "target")).resolve() / "plugin-ai"
subprocess.run(["cargo", "build", "--locked", "--target", target, "--release", "--target-dir", directory],
               cwd=base, env=env, check=True)
guest = directory / target / "release" / "loomgit_plugin_ai.wasm"
output = base.parents[1] / "dist" / f"LoomGit-{version}-windows-x64"
output.mkdir(parents=True, exist_ok=True)
archive = output / f"loomgit-plugin-ai-{version}.zip"
with ZipFile(archive, "w") as package:
    for name, path in [("plugin.toml", base / "plugin.toml"), (manifest["wasm"], guest), ("README.md", base / "README.md")]:
        package.writestr(ZipInfo(name), path.read_bytes(), compress_type=ZIP_DEFLATED)
print(archive)
