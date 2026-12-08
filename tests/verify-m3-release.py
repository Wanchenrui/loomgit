"""Verify the four local LoomGit distributions. Run on either packaging platform."""
import hashlib
import io
import json
from pathlib import Path
import re
import struct
import tomllib
import sys
import xml.etree.ElementTree as ET
import zipfile
import zlib


def digest(data):
    return hashlib.sha256(data).hexdigest()


def embedded(archive, suffix):
    names = [name for name in archive.namelist() if name.endswith(suffix)]
    if len(names) != 1:
        raise ValueError(f"Expected one {suffix}, found {names}")
    return archive.read(names[0])


def verify_sums(folder, files):
    expected = {name: digest(data) for name, data in files.items()}
    entries = {}
    for line in (folder / "SHA256SUMS.txt").read_text("utf-8-sig").splitlines():
        checksum, name = line.split(maxsplit=1)
        name = name.lstrip("*")
        assert name not in entries, name
        entries[name] = checksum.lower()
    assert entries == expected, folder


def verify_guest(binary, expected):
    if expected in binary:
        return
    header = b"LoomGit embedded-diff\0" + struct.pack("<I", len(expected))
    offset = binary.index(header) + len(header)
    packed, = struct.unpack_from("<I", binary, offset)
    assert zlib.decompress(binary[offset + 4:offset + 4 + packed]) == expected


def verify(folder, installed_desktop=None):
    names = ("loomgit-daemon.exe", "LoomGit_0.9.0_x64-setup.exe",
             "loomgit-vscode-0.9.0.vsix", "loomgit-eclipse-p2-0.9.0.zip")
    files = {name: (folder / name).read_bytes() for name in names}
    win, desktop, vsix, site = files.values()
    addon = "loomgit-plugin-ai-0.9.0.zip"
    files[addon] = (folder / addon).read_bytes()
    with zipfile.ZipFile(io.BytesIO(files[addon])) as optional:
        assert set(optional.namelist()) == {"plugin.toml", "plugin-ai.wasm", "README.md"}
        guest = optional.read("plugin-ai.wasm")
        assert guest.startswith(b"\0asm") and len(guest) > 8
    def isolated(data):
        assert b"plugin-ai.wasm" not in data and guest not in data
        if data.startswith(b"PK\x03\x04"):
            with zipfile.ZipFile(io.BytesIO(data)) as archive:
                for entry in archive.namelist():
                    isolated(archive.read(entry))
    for name in names:
        isolated(files[name])
    root = Path(__file__).resolve().parents[1]
    wasm = (root / "packages/plugin-embedded-diff/embedded-diff.wasm").read_bytes()
    assert wasm.startswith(b"\0asm")
    verify_guest(win, wasm)
    if installed_desktop:
        isolated(installed_desktop.read_bytes())
        verify_guest(installed_desktop.read_bytes(), wasm)
    assert win[:2] == desktop[:2] == b"MZ"
    assert b"loomgit-daemon 0.9.0" in win and len(win) < 8_000_000
    with zipfile.ZipFile(io.BytesIO(vsix)) as extension:
        assert json.loads(extension.read("extension/package.json"))["version"] == "0.9.0"
        assert extension.read("extension/bin/win32-x64/loomgit-daemon.exe") == win
        assert json.loads(extension.read("extension/package.json"))["extensionKind"] == ["workspace"]
        linux_item = extension.getinfo("extension/bin/linux-x64/loomgit-daemon")
        assert linux_item.create_system == 3 and (linux_item.external_attr >> 16) & 0o777 == 0o755
        vsix_linux = extension.read(linux_item)
    classes = {}
    dependency_majors = {}
    with zipfile.ZipFile(io.BytesIO(site)) as repository:
        with zipfile.ZipFile(io.BytesIO(repository.read("content.jar"))) as metadata:
            catalog = ET.fromstring(metadata.read("content.xml"))
            assert catalog.find(".//unit[@id='com.loomgit.eclipse.feature.feature.group'][@version='0.9.0']") is not None
        for name in repository.namelist():
            if not name.startswith("plugins/") or not name.endswith(".jar") or name.startswith("plugins/com.loomgit."):
                continue
            with zipfile.ZipFile(io.BytesIO(repository.read(name))) as dependency:
                majors = sorted({struct.unpack_from(">H", dependency.read(entry), 6)[0]
                                 for entry in dependency.namelist() if entry.endswith(".class")})
                assert all(major == 55 for major in majors), (name, majors)
                dependency_majors[name] = majors
        for plugin in ("core", "ui", "egit.bridge"):
            name = f"plugins/com.loomgit.eclipse.{plugin}_0.9.0.jar"
            with zipfile.ZipFile(io.BytesIO(repository.read(name))) as bundle:
                majors = [struct.unpack_from(">H", bundle.read(entry), 6)[0]
                          for entry in bundle.namelist() if entry.endswith(".class")]
                assert majors and set(majors) == {55}, (plugin, majors)
                classes[plugin] = len(majors)
                if plugin == "core":
                    if "bin/gson.jar" in bundle.namelist():
                        with zipfile.ZipFile(io.BytesIO(bundle.read("bin/gson.jar"))) as gson:
                            versions = [struct.unpack_from(">H", gson.read(entry), 6)[0]
                                        for entry in gson.namelist() if entry.endswith(".class")]
                            assert versions and set(versions) == {55}
                            classes["gson"] = len(versions)
                    assert bundle.read("bin/win32-x86_64/loomgit-daemon.exe") == win
                    linux = bundle.read("bin/linux-x86_64/loomgit-daemon")
                    assert linux[:6] == b"\x7fELF\x02\x01" and struct.unpack_from("<H", linux, 18)[0] == 62
                    assert b"loomgit-daemon 0.9.0" in linux and len(linux) < 8_000_000
                    verify_guest(linux, wasm)
    linux_dir = folder.parent / "LoomGit-0.9.0-linux-x64"
    assert (linux_dir / "loomgit-daemon").read_bytes() == linux == vsix_linux
    verify_sums(folder, files)
    verify_sums(linux_dir, {"loomgit-daemon": linux})
    packages = set()
    for lock in ("Cargo.lock", "packages/plugin-embedded-diff/Cargo.lock", "packages/plugin-ai/Cargo.lock"):
        packages.update(p["name"] for p in tomllib.loads((root / lock).read_text("utf-8"))["package"])
    pnpm = (root / "pnpm-lock.yaml").read_text("utf-8").split("\npackages:\n", 1)[1].split("\nsnapshots:", 1)[0]
    for entry in re.findall(r"^  (\S.*):$", pnpm, re.M):
        packages.add(entry.strip("'\"").rsplit("@", 1)[0])
    legacy = json.loads((root / "app/package-lock.json").read_text("utf-8"))["packages"]
    packages.update(name.rsplit("node_modules/", 1)[-1] for name in legacy if name)
    ai = sorted(p for p in packages if re.search(
        r"^ai$|(^|[-/@_])(ai-sdk|openai|anthropic|ollama|langchain|llama|candle|transformers|hf-hub|onnxruntime)([-/@_]|$)", p, re.I))
    assert not ai, ai
    return {"version": "0.9.0", "optionalGuestInCore": 0, "optionalGuestSha256": digest(guest), "embeddedPluginSha256": digest(wasm), "aiDependencies": ai, "dependencyNamesChecked": len(packages), "assets": {name: {"bytes": len(data), "sha256": digest(data)}
            for name, data in files.items()}, "p2LinuxDaemon": {"bytes": len(linux), "sha256": digest(linux)},
            "p2ClassMajor": 55, "classCounts": classes, "dependencyClassMajors": dependency_majors}


if __name__ == "__main__":
    print(json.dumps(verify(Path(sys.argv[1]), Path(sys.argv[2]) if len(sys.argv) > 2 else None), indent=2))
