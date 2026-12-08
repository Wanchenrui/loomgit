"""Compile pinned Cargo sources from verified archives with musl Clang or Windows GCC."""
import hashlib
import os
from pathlib import Path, PurePosixPath
import posixpath
import re
import subprocess
import sys
import tarfile
import tomllib


def source_bytes(path, registry, stdin=None):
    registry_id, package, *relative = path.resolve().relative_to(registry).parts
    cache = registry.parent / "cache" / registry_id / (package + ".crate")
    lock = Path(__file__).resolve().parents[1] / "Cargo.lock"
    packages = tomllib.loads(lock.read_text("utf-8"))["package"]
    checksum = next(p["checksum"] for p in packages if p["name"] + "-" + p["version"] == package)
    if hashlib.sha256(cache.read_bytes()).hexdigest() != checksum:
        raise ValueError(f"Cargo checksum mismatch for {package}")

    with tarfile.open(cache) as archive:
        entries = {entry.name: entry for entry in archive if entry.isfile()}

        def expand(content, parent, ancestors):
            def include(match):
                dirs = [parent] if match[1] == b'"' else []
                for directory in dirs + [package + "/src", package + "/include"]:
                    name = posixpath.normpath(posixpath.join(directory, match[2].decode()))
                    if name in entries:
                        if name in ancestors:
                            return b"\n"
                        data = archive.extractfile(entries[name]).read()
                        return b"\n" + expand(data, posixpath.dirname(name), ancestors | {name}) + b"\n"
                return match[0]

            return re.sub(rb'^[ \t]*#[ \t]*include[ \t]+([<"])([^>"]+)[>"][^\r\n]*',
                          include, content, flags=re.MULTILINE)

        name = str(PurePosixPath(package, *relative))
        if stdin is not None:
            return expand(stdin, name, set())
        return expand(archive.extractfile(entries[name]).read(), posixpath.dirname(name), {name})


def main(args):
    registry = (Path(os.environ["CARGO_HOME"]) / "registry" / "src").resolve()
    if args[:1] == ["--windows"]:
        args = args[1:]
        compiler = ["gcc"]
    else:
        compiler = [os.environ["LOOMGIT_MUSL_CLANG"], "--no-default-config", "--target=x86_64-unknown-linux-musl"]
        compiler.extend(["-nostdlibinc", "-D_DEFAULT_SOURCE=1"])
        include = Path(os.environ["LOOMGIT_MUSL_HEADERS"])
        for directory in ("x86_64-linux-musl", "generic-musl", "x86-linux-any", "any-linux-any"):
            compiler.extend(["-isystem", str(include / directory)])

    # Compact grammars arrive on stdin. cc-rs also builds the original public parser and scanners.
    input_bytes = None
    for i, arg in enumerate(args):
        path = Path(arg)
        if path.suffix in (".c", ".cc", ".cpp") and path.resolve().is_relative_to(registry):
            input_bytes = source_bytes(path, registry)
            lang = "c" if path.suffix == ".c" else "c++"
            args[i:i+1] = ["-iquote", str(path.resolve().parent), "-x", lang, "-"]
            break
    else:
        if "-" in args and "-c" in args:
            dirs = [Path(args[i+1]) for i, arg in enumerate(args[:-1]) if arg == "-I"]
            dirs.extend(Path(arg[2:]) for arg in args if arg.startswith("-I") and len(arg) > 2)
            location = next((p for p in dirs if p.resolve().is_relative_to(registry)), None)
            if location:
                input_bytes = source_bytes(location, registry, sys.stdin.buffer.read())
    return subprocess.run(compiler + args, input=input_bytes).returncode


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
