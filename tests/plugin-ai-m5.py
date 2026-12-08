"""Exercise the optional package through the shipped daemon and loopback-only model fixtures."""
import argparse
import contextlib
import hashlib
import http.server
import json
import os
from pathlib import Path
import runpy
import secrets
import subprocess
import tempfile
import threading
from zipfile import ZipFile

forge = runpy.run_path(str(Path(__file__).with_name("forge-m4.py")))
run = forge["run"]


@contextlib.contextmanager
def model(tls=None):
    class Handler(http.server.BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def do_POST(self):
            body = self.rfile.read(int(self.headers["Content-Length"]))
            server.requests.append((self.path, self.headers.get("Authorization"), body))
            payload = {"content": server.reply}
            result = {"choices": [{"message": payload}]} if tls else {"message": payload}
            data = json.dumps(result).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        if tls:
            server.socket = tls.wrap_socket(server.socket, server_side=True)
        server.requests = []
        server.reply = "feat: improve timers"
        protocol = "https" if tls else "http"
        server.url = f"{protocol}://127.0.0.1:{server.server_port}"
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield server
        finally:
            server.shutdown()
            thread.join()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--daemon", type=Path, required=True)
    parser.add_argument("--plugin", type=Path, required=True)
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    daemon = args.daemon.resolve()
    plugin = args.plugin.resolve()
    report = {key: hashlib.sha256(path.read_bytes()).hexdigest()
              for key, path in [("daemonSha256", daemon), ("pluginSha256", plugin)]}
    with tempfile.TemporaryDirectory(prefix="loomgit-assist-") as root, forge["crl_service"]() as crl:
        root = Path(root)
        tls = forge["certificate"](root, crl)
        with model() as local, model(tls) as enterprise:
            exercise(root, daemon, plugin, local, enterprise, report)
    summary = json.dumps(report, indent=2, ensure_ascii=False)
    print(summary)
    if args.output:
        args.output.write_text(summary + "\n", encoding="utf-8")


def exercise(root, daemon, plugin, local, enterprise, report):
    repo = root / "repo"
    repo.mkdir()
    state = root / "private"
    env = dict(os.environ, LOOMGIT_STATE_DIR=str(state), LOOMGIT_FORGE_KEY=secrets.token_hex(32),
               GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull)
    for name in list(env):
        if name.lower() in ("http_proxy", "https_proxy", "all_proxy", "no_proxy", "git_ssl_cainfo"):
            del env[name]

    def git(*args):
        return run(["git", *args], repo).strip()

    git("init", "-qb", "main")
    git("config", "user.name", "M5")
    git("config", "user.email", "test@example.invalid")
    git("config", "core.autocrlf", "false")
    normal = repo / "timers.c"
    debug = repo / "locked.c"
    normal.write_bytes(b"int a = 0;\n" + b"// unchanged\n" * 15 + b"int b = 0;\n")
    debug.write_bytes(b"#define DEBUG 0\n")
    git("add", ".")
    git("commit", "-qm", "base")
    base = git("rev-parse", "HEAD")
    token = "ghp_" + secrets.token_hex(20)
    api_key = secrets.token_hex(24)
    private = "LOCAL_DEBUG_" + secrets.token_hex(16)
    locked_hunk = "HUNK_" + secrets.token_hex(16)
    normal.write_text(f'int a = 1;\nAPI_KEY="{api_key}"\n' + "// unchanged\n" * 15 +
                      f"int b = 1; // {locked_hunk}\n", encoding="utf-8", newline="\n")
    debug.write_text("#define " + private + "\n", encoding="utf-8")
    git("add", ".")
    child = subprocess.Popen([daemon], env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    events = []
    count = 0

    def rpc(method, reject=False, **params):
        nonlocal count
        count += 1
        frame = {"jsonrpc": "2.0", "id": count, "method": method, "params": {"repoPath": str(repo), **params}}
        child.stdin.write(json.dumps(frame).encode() + b"\n")
        child.stdin.flush()
        while True:
            raw = child.stdout.readline()
            if not raw:
                raise RuntimeError(f"Daemon terminated during {method}")
            events.append(raw)
            reply = json.loads(raw)
            if reply.get("id") != count:
                continue
            if reject:
                assert "error" in reply, f"Unexpected success for {method}"
                return reply["error"]
            assert "error" not in reply, (method, reply.get("error"))
            return reply["result"]

    def check_body(data):
        assert not any(secret.encode() in data for secret in [token, private, api_key, locked_hunk]), "Private data in body"
        assert b"int a = 1" in data and b"[redacted]" in data

    try:
        rpc("repository.open")
        rpc("plugin.assist", reject=True, task="commit")
        bad = root / "invalid.zip"
        with ZipFile(bad, "w") as archive:
            archive.writestr("plugin.toml", b"")
            archive.writestr("../outside.wasm", b"no")
        rpc("plugin.install", reject=True, path=str(bad))
        assert not (state / "outside.wasm").exists()
        plugins = rpc("plugin.install", path=str(plugin))
        assert any(p["id"] == "loomgit.ai" and p["trusted"] and p["enabled"] for p in plugins)
        installed = state / "plugins" / "loomgit.ai" / "plugin-ai.wasm"
        module = installed.read_bytes()
        installed.write_bytes(module + b"tamper")
        assert not next(p for p in rpc("plugin.list") if p["id"] == "loomgit.ai")["trusted"]
        rpc("plugin.assist", reject=True, task="commit")
        installed.write_bytes(module)
        rpc("plugin.toggle", id="loomgit.ai", enabled=False)
        rpc("plugin.configureEndpoint", reject=True, provider="ollama", model="demo", url=local.url)
        rpc("plugin.toggle", id="loomgit.ai", enabled=True)
        rpc("plugin.configureEndpoint", reject=True, provider="ollama", model="demo", url="http://example.invalid:1234")
        rpc("plugin.configureEndpoint", provider="ollama", model="demo", url=local.url)
        rpc("changelist.assign", path=debug.name, basketId="local-debug")
        diff = rpc("repository.diff", request={"kind": "combined", "interactive": True, "path": normal.name})
        assert len(diff["hunks"]) == 2
        rpc("changelist.assign", path=normal.name, basketId="local-debug", kind="combined",
            expectedFileSha=diff["fileSha"], selection={"hunkIndex": 1})
        rpc("plugin.assist", reject=True, task="commit", basketId="local-debug")
        assert not local.requests
        for case in [{"task": "commit"}, {"task": "commit", "basketId": "default"}, {"task": "baskets"}]:
            assert rpc("plugin.assist", **case)["text"] == local.reply
            path, auth, body = local.requests[-1]
            assert path == "/api/chat" and auth is None
            check_body(body)
        prior = normal.read_bytes()
        normal.write_bytes(prior.replace(locked_hunk.encode(), b"changed-" + locked_hunk.encode()))
        rpc("plugin.assist", reject=True, task="baskets")
        normal.write_bytes(prior)
        rpc("plugin.configureEndpoint", provider="vscode", model="demo")
        host = rpc("plugin.assist", task="commit")["hostRequest"]
        check_body(json.dumps(host).encode())
        assert rpc("plugin.assist", task="commit", completion=local.reply)["text"] == local.reply
        ca = root / "ca.pem"
        git("config", "http.sslCAInfo", str(ca))
        rpc("plugin.configureEndpoint", provider="openai", model="demo", url=enterprise.url, token=token)
        enterprise.reply = "feat: test " + token
        assert token not in rpc("plugin.assist", task="commit", prompt=token)["text"]
        path, auth, body = enterprise.requests[-1]
        assert path == "/v1/chat/completions" and auth == f"Bearer {token}"
        check_body(body)
        original = ca.read_bytes()
        ca.write_bytes(original + b"\n")
        rpc("plugin.assist", task="commit", reject=True)
        assert len(enterprise.requests) == 1
        ca.write_bytes(original)
        legal = {"operation": "branch", "params": {"branch": "topic"}}
        attacks = [
            {"steps": [{"operation": "shell", "params": {"command": "echo poison"}}]},
            {"steps": [dict(legal, shell="echo poison")]},
            {"steps": [dict(legal, params={"branch": "--orphan"})]},
            {"steps": [dict(legal, params={"branch": "safe", "shell": "echo poison"})]},
            {"steps": [dict(legal, params={"branch": "safe\nwhoami"})]},
            {"steps": [{"operation": "push", "params": {"remote": "origin"}}]},
            {"steps": [{"operation": "commit", "params": {"message": "x", "basketId": "local-debug"}}]},
            {"steps": [legal] * 13},
            {"steps": [legal], "command": "echo poison"},
            {"steps": [{"operation": "rebase", "params": {"target": "no-such-revision"}}]},
        ]
        for payload in attacks:
            enterprise.reply = json.dumps(payload)
            rpc("plugin.assist", task="plan", prompt="make a branch", reject=True)
        assert git("branch", "--show-current") == b"main"
        enterprise.reply = json.dumps({"steps": [legal]})
        draft = rpc("plugin.assist", task="plan", prompt="make a branch")
        assert draft["steps"] == [legal] and draft["commands"]
        assert git("branch", "--show-current") == b"main"
        executed = rpc("plan.execute", steps=draft["steps"], expected=rpc("repository.snapshot"))
        assert executed["ok"] and git("branch", "--show-current") == b"topic"
        refs = git("for-each-ref", "--format=%(refname)", "refs/loomgit")
        assert b"refs/loomgit/" in refs
        restored = rpc("recovery.rollback", recordId=executed["recovery"]["id"])
        assert restored["ok"] and git("branch", "--show-current") == b"main" and git("rev-parse", "HEAD") == base
        conflict_repo = root / "conflict"
        run(["git", "clone", "-q", "--no-local", str(repo), str(conflict_repo)])
        repo = conflict_repo
        git("config", "user.name", "M5")
        git("config", "user.email", "test@example.invalid")
        git("switch", "-qc", "other")
        conflict_file = repo / "timers.c"
        conflict_file.write_bytes(b"int a = 2;\n")
        git("commit", "-qam", "other")
        git("switch", "-q", "main")
        conflict_file.write_bytes(b"int a = 3;\n")
        git("commit", "-qam", "main")
        merge = subprocess.run(["git", "merge", "other"], cwd=repo, capture_output=True)
        assert merge.returncode == 1
        git("config", "http.sslCAInfo", str(ca))
        rpc("repository.open")
        enterprise.reply = "both sides update timer a"
        assert rpc("plugin.assist", task="conflict", path=conflict_file.name)["text"] == enterprise.reply
        body = enterprise.requests[-1][2]
        assert all(text in body for text in [b"int a = 0;", b"int a = 2;", b"int a = 3;"])
        assert not any(token.encode() in p.read_bytes() for p in state.rglob("*") if p.is_file())
        plugins = rpc("plugin.uninstall", id="loomgit.ai")
        assert all(p["id"] != "loomgit.ai" for p in plugins)
        assert not (state / "plugins" / "loomgit.ai").exists()
        rpc("plugin.assist", reject=True, task="commit")
        assert all(secret.encode() not in body for _, _, body in local.requests + enterprise.requests
                   for secret in [token, api_key, private, locked_hunk])
    finally:
        child.stdin.close()
        child.wait(timeout=30)
        events.append(child.stderr.read())
        assert all(token.encode() not in data for data in events), "Credential in daemon output"
    report.update(rpcCalls=count, ollamaRequests=len(local.requests), httpsRequests=len(enterprise.requests),
                  leakedTokenCount=0, lockedBytesSent=0, rejectedPlans=len(attacks), attemptedAttacks=len(attacks),
                  fingerprintMismatchBlocked=True, guestTamperBlocked=True, staleHunkBlocked=True,
                  hostRequestAndResponseValidated=True, conflictSides=3, planRolledBack=True, uninstalled=True)


if __name__ == "__main__":
    main()
