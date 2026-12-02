"""Verify the four local M3 distributions. Run on either packaging platform."""
import hashlib
import io
import json
from pathlib import Path
import struct
import sys
import xml.etree.ElementTree as ET
import zipfile


def digest(data):
    return hashlib.sha256(data).hexdigest()


def embedded(archive, suffix):
    names = [name for name in archive.namelist() if name.endswith(suffix)]
    if len(names) != 1:
        raise ValueError(f"Expected one {suffix}, found {names}")
    return archive.read(names[0])


def verify(folder):
    names = ("loomgit-daemon.exe", "LoomGit_0.6.0_x64-setup.exe",
             "loomgit-vscode-0.6.0.vsix", "loomgit-eclipse-p2-0.6.0.zip")
    files = {name: (folder / name).read_bytes() for name in names}
    win, desktop, vsix, site = files.values()
    assert win[:2] == desktop[:2] == b"MZ"
    assert b"loomgit-daemon 0.6.0" in win and len(win) < 8_000_000
    with zipfile.ZipFile(io.BytesIO(vsix)) as extension:
        assert json.loads(extension.read("extension/package.json"))["version"] == "0.6.0"
        assert embedded(extension, "/loomgit-daemon.exe") == win
    classes = {}
    with zipfile.ZipFile(io.BytesIO(site)) as repository:
        with zipfile.ZipFile(io.BytesIO(repository.read("content.jar"))) as metadata:
            root = ET.fromstring(metadata.read("content.xml"))
            assert root.find(".//unit[@id='com.loomgit.eclipse.feature.feature.group'][@version='0.6.0']") is not None
        for plugin in ("core", "ui", "egit.bridge"):
            name = f"plugins/com.loomgit.eclipse.{plugin}_0.6.0.jar"
            with zipfile.ZipFile(io.BytesIO(repository.read(name))) as bundle:
                majors = [struct.unpack_from(">H", bundle.read(entry), 6)[0]
                          for entry in bundle.namelist() if entry.endswith(".class")]
                assert majors and set(majors) == {55}, (plugin, majors)
                classes[plugin] = len(majors)
                if plugin == "core":
                    assert bundle.read("bin/win32-x86_64/loomgit-daemon.exe") == win
                    linux = bundle.read("bin/linux-x86_64/loomgit-daemon")
                    assert linux[:6] == b"\x7fELF\x02\x01" and struct.unpack_from("<H", linux, 18)[0] == 62
                    assert b"loomgit-daemon 0.6.0" in linux and len(linux) < 8_000_000
    return {"version": "0.6.0", "assets": {name: {"bytes": len(data), "sha256": digest(data)}
            for name, data in files.items()}, "p2LinuxDaemon": {"bytes": len(linux), "sha256": digest(linux)},
            "p2ClassMajor": 55, "classCounts": classes}


if __name__ == "__main__":
    print(json.dumps(verify(Path(sys.argv[1])), indent=2))
