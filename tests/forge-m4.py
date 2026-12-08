"""End-to-end contract checks against local GHES and GitLab TLS endpoints."""
import argparse
import base64
import contextlib
import hashlib
import http.server
import json
import os
from pathlib import Path
import secrets
import select
import socket
import shutil
import ssl
import subprocess
import tempfile
import threading
from urllib.parse import parse_qs, unquote, urlsplit


def run(args, cwd=None, data=None):
    return subprocess.run(args, cwd=cwd, input=data, capture_output=True, check=True).stdout


@contextlib.contextmanager
def crl_service():
    files = {}
    class Handler(http.server.BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def do_GET(self):
            data = files.get(self.path)
            if data is None:
                self.send_error(404)
                return
            self.send_response(200)
            self.send_header("Content-Type", "application/pkix-crl")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}", files
        finally:
            server.shutdown()
            worker.join()


def certificate(root, distribution):
    origin, files = distribution
    crl_path = "/" + secrets.token_hex(8) + ".crl"
    (root / "ca-index").write_bytes(b"")
    config = root / "openssl.cnf"
    config.write_text("[req]\ndistinguished_name=dn\nprompt=no\n[dn]\nCN=Local Forge CA\n"
                      "[ca]\ndefault_ca=authority\n[authority]\ndatabase=ca-index\ncertificate=ca.pem\n"
                      "private_key=ca.key\ndefault_md=sha256\ndefault_crl_days=1\n"
                      "[root_ca]\nbasicConstraints=critical,CA:TRUE\nkeyUsage=critical,keyCertSign,cRLSign\n"
                      "[server]\nbasicConstraints=CA:FALSE\nkeyUsage=digitalSignature,keyEncipherment\n"
                      "extendedKeyUsage=serverAuth\nsubjectAltName=IP:127.0.0.1,DNS:localhost\n"
                      f"crlDistributionPoints=URI:{origin}{crl_path}\n")
    openssl = os.environ.get("OPENSSL", "openssl")
    run([openssl, "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1", "-config", str(config),
         "-extensions", "root_ca", "-keyout", "ca.key", "-out", "ca.pem"], root)
    run([openssl, "req", "-newkey", "rsa:2048", "-nodes", "-config", str(config), "-subj", "/CN=localhost",
         "-keyout", "server.key", "-out", "server.csr"], root)
    run([openssl, "x509", "-req", "-in", "server.csr", "-CA", "ca.pem", "-CAkey", "ca.key",
         "-CAcreateserial", "-days", "1", "-extfile", str(config), "-extensions", "server", "-out", "server.pem"], root)
    run([openssl, "ca", "-gencrl", "-config", str(config), "-out", "ca.crl.pem"], root)
    files[crl_path] = run([openssl, "crl", "-in", "ca.crl.pem", "-outform", "DER"], root)
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(root / "server.pem", root / "server.key")
    return context


@contextlib.contextmanager
def forwarding_proxy(forge):
    tunnels = []
    endpoint = forge.server.server_address
    class Handler(http.server.BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def do_CONNECT(self):
            if self.path != urlsplit(forge.origin).netloc or self.headers.get("Authorization"):
                self.send_error(403)
                return
            tunnels.append(self.path)
            with socket.create_connection(endpoint, timeout=5) as upstream:
                self.send_response(200)
                self.end_headers()
                sockets = [self.connection, upstream]
                while True:
                    ready, _, _ = select.select(sockets, [], [], 10)
                    if not ready:
                        return
                    for incoming in ready:
                        data = incoming.recv(65536)
                        if not data:
                            return
                        (upstream if incoming is self.connection else self.connection).sendall(data)

    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}", tunnels
        finally:
            server.shutdown()
            worker.join()


class Forge:
    def __init__(self, kind, tls, sha):
        self.kind, self.sha = kind, sha
        self.token = ("ghp_" if kind == "github" else "glpat-") + secrets.token_hex(18)
        self.requests, self.records, self.errors = {}, [], []
        self.discussions = []
        self.remaining, self.played, self.merged = 1, False, False
        self.approved = False
        self.page_case = None
        self.race_on_merge = False
        self.community = False
        self.git_requests = 0
        outer = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def log_message(self, *_):
                pass

            def handle_api(self):
                try:
                    url = urlsplit(self.path)
                    payload = self.rfile.read(int(self.headers.get("Content-Length", 0)))
                    if ".git/" in url.path:
                        name = "x-access-token" if outer.kind == "github" else "oauth2"
                        expected = b"Basic " + base64.b64encode((name + ":" + outer.token).encode())
                        assert self.headers.get("Authorization", "").encode() == expected
                        action = url.path.split(".git/", 1)[1]
                        assert action in ("info/refs", "git-upload-pack")
                        env = dict(os.environ, GIT_PROJECT_ROOT=str(outer.bare.parent), GIT_HTTP_EXPORT_ALL="1",
                                   PATH_INFO="/" + outer.bare.name + "/" + action, QUERY_STRING=url.query,
                                   REQUEST_METHOD=self.command, CONTENT_TYPE=self.headers.get("Content-Type",""),
                                   CONTENT_LENGTH=str(len(payload)), HTTP_GIT_PROTOCOL=self.headers.get("Git-Protocol",""))
                        reply = subprocess.run(["git", "http-backend"], input=payload, env=env,
                                               capture_output=True, check=True).stdout
                        headers, content = reply.split(b"\r\n\r\n", 1)
                        self.send_response(200)
                        for row in headers.split(b"\r\n"):
                            key, value = row.decode().split(":", 1)
                            self.send_header(key, value.strip())
                        self.send_header("Content-Length", str(len(content)))
                        self.end_headers()
                        self.wfile.write(content)
                        outer.git_requests += 1
                        return
                    body = json.loads(payload) if payload else {}
                    auth = self.headers.get("Authorization", "")
                    status, result = outer.handle(self.command, url.path, parse_qs(url.query), body, auth)
                except Exception as exc:
                    outer.errors.append(str(exc))
                    status, result = 500, {"message": str(exc)}
                raw = result.encode() if isinstance(result, str) else json.dumps(result).encode()
                self.send_response(status)
                if status == 302:
                    self.send_header("Location", result)
                self.send_header("Content-Length", str(len(raw)))
                self.send_header("Content-Type", "application/json")
                self.end_headers()
                self.wfile.write(raw)

            do_GET = do_POST = do_PATCH = do_PUT = handle_api

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.server.socket = tls.wrap_socket(self.server.socket, server_side=True)
        self.origin = f"https://localhost:{self.server.server_port}"
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()

    def close(self):
        self.server.shutdown()
        self.server.server_close()
        self.thread.join()

    def handle(self, method, path, query, body, auth):
        self.records.append([method, path])
        if path == "/login/device/code":
            assert not auth and body["client_id"] == "loomgit-test"
            return 200, dict(device_code="device-secret", user_code="TEST-CODE",
                             verification_uri=self.origin + "/login/device", interval=1, expires_in=60)
        if path == "/login/oauth/access_token":
            assert not auth and body["device_code"] == "device-secret"
            return 200, dict(access_token=self.token)
        if path == "/logs/signed":
            assert not auth and query == {"sig": ["test-log"]}
            return 200, "\x1b[31mfailed\x1b[0m " + self.token
        if auth != "Bearer " + self.token:
            return 401, {"message": "Authentication required"}
        if query.get("state") == ["invalid"]:
            return 422, {"message": "Credential echo " + self.token + " ghp_fake123 glpat-fake456"}
        if self.kind == "github":
            if path == "/api/graphql":
                assert "reviewThreads" in body["query"]
                notes = [dict(databaseId=5, author={"login": "owner"}, body="```suggestion\nint target = 2; /* 建议 */\n```",
                              commit={"oid": self.sha})]
                thread = dict(id="thread1", isResolved=True, isOutdated=False, path="src.c", line=2, startLine=2, diffSide="RIGHT", comments={"nodes": notes, "pageInfo": {}})
                return 200, {"data": {"repository": {"pullRequest": {"reviewThreads": {"nodes": [thread], "pageInfo": {}}}}}}
            assert path.startswith("/api/v3/repos/group/repo/")
            part = path.removeprefix("/api/v3/repos/group/repo")
            if part == "/pulls":
                if method == "GET":
                    head = query.get("head", [None])[0]
                    return 200, [v for v in self.requests.values() if not head or v["head"]["ref"] == head.split(":")[1]]
                assert body["body"] == "GitHub review template"
                i = len(self.requests) + 1
                self.requests[i] = dict(number=i, head={"ref": body["head"], "sha": self.sha}, base={"ref": body["base"]},
                                        title=body["title"], body=body["body"], state="open", mergeable=True, draft=False)
                return 201, self.requests[i]
            if part == "/pulls/1":
                if method == "PATCH":
                    self.requests[1]["base"]["ref"] = body["base"]
                return 200, self.requests[1]
            if part == "/pulls/1/files":
                return 200, [{"filename": "src.c", "patch": "@@ -2 +2 @@\n-int target = 0;\n+int target = 1;"}]
            if part == "/pulls/1/comments":
                assert body["line"] == 2 and body["side"] == "RIGHT" and body["commit_id"] == self.sha
                return 201, {"id": 5}
            if part == "/pulls/1/reviews":
                if method == "POST":
                    self.approved = body["event"] == "APPROVE"
                    return 200, {"state": "APPROVED"}
                if self.page_case in ("withdrawal", "overflow"):
                    if query["page"] == ["1"] or self.page_case == "overflow":
                        return 200, [{"user": {"login": "owner"}, "state": "APPROVED"}] * 100
                    return 200, [{"user": {"login": "owner"}, "state": "DISMISSED"}]
                return 200, [{"user": {"login": "owner"}, "state": "APPROVED"}] if self.approved else []
            if part == "/pulls/1/commits":
                first = query["page"] == ["1"]
                return 200, [{"commit": {"verification": {"verified": first}}}] * (100 if first else 1)
            if part.startswith("/branches/") and part.endswith("/protection"):
                return 404, {}
            if part.startswith("/rules/branches/"):
                extra = [{"type": "required_signatures"}] if self.page_case == "unsigned" else []
                return 200, extra + [{"type": "required_linear_history"},
                             {"type": "pull_request", "parameters": {"required_approving_review_count": 1}},
                             {"type": "required_status_checks", "parameters": {"required_status_checks": [{"context": "build"}]}}]
            if part.endswith("/check-runs"):
                return 200, {"check_runs": [{"name": "build", "conclusion": "success"}]}
            if part.endswith("/statuses"):
                return 200, []
            if part == "/actions/runs":
                return 200, {"workflow_runs": [{"id": 7, "name": "CI", "status": "completed", "conclusion": "failure"}]}
            if part == "/actions/runs/7/jobs":
                return 200, {"jobs": [{"id": 8, "name": "test", "conclusion": "failure"}]}
            if part == "/actions/jobs/8/logs":
                return 302, f"https://127.0.0.1:{self.server.server_port}/logs/signed?sig=test-log"
            if part == "/actions/jobs/8/rerun":
                return 201, {}
            if part == "/pulls/1/merge":
                assert body == {"sha": self.sha, "merge_method": "squash"} and self.approved
                if self.race_on_merge:
                    return 409, {"message": "Head SHA changed during merge"}
                self.merged = True
                return 200, {"merged": True}
        else:
            assert path.startswith("/api/v4/projects/group%2Fsub%2Frepo/")
            part = path.removeprefix("/api/v4/projects/group%2Fsub%2Frepo")
            if part == "/merge_requests":
                if method == "GET":
                    return 200, list(self.requests.values())
                assert body["description"] == "GitLab review template" and body["squash"] and body["remove_source_branch"]
                self.requests[1] = dict(iid=1, sha=self.sha, title=body["title"], source_branch=body["source_branch"],
                                        target_branch=body["target_branch"], description=body["description"], state="opened",
                                        diff_refs={"head_sha": self.sha, "start_sha": "a"*40, "base_sha": "b"*40})
                return 201, self.requests[1]
            mr = self.requests.get(1, {})
            if part == "/merge_requests/1":
                return 200, dict(mr, blocking_discussions_resolved=bool(self.discussions) and self.discussions[0]["notes"][0]["resolved"])
            if part.endswith("/approval_state"):
                assert not self.community, "GitLab CE has no licensed rule endpoint"
                return 200, {"rules": [{"name": "maintainers", "approvals_required": 1, "approved": self.approved}]}
            if part.endswith("/approvals"):
                if self.community:
                    return 200, {"approved":True,"user_can_approve":True,"user_has_approved":True,"approved_by":[{"user":{"username":"owner"}}]}
                return 200, {"approvals_required": 1, "approvals_left": int(not self.approved), "approved_by": []}
            if part.endswith("/approve"):
                assert body["sha"] == self.sha
                self.approved = True
                return 200, {}
            if part.endswith("/discussions"):
                if method == "POST":
                    pos = body["position"]
                    assert pos == dict(mr["diff_refs"], new_line=2, new_path="src.c", old_path="src.c", position_type="text")
                    self.discussions.append({"id": "d1", "notes": [{"id": 5, "body": body["body"], "author": {"username": "owner"},
                                                                     "resolvable": True, "resolved": False, "position": pos}]})
                    return 201, self.discussions[0]
                return 200, self.discussions
            if part.endswith("/discussions/d1"):
                self.discussions[0]["notes"][0]["resolved"] = body["resolved"]
                return 200, self.discussions[0]
            if part.endswith("/diffs"):
                return 200, [{"new_path": "src.c", "diff": "@@ -2 +2 @@\n-int target = 0;\n+int target = 1;"}]
            if part.endswith("/pipelines"):
                return 200, [{"id": 7, "status": "failed", "ref": "feature"}]
            if part.endswith("/pipelines/7/jobs"):
                return 200, [dict(id=8,name="compile",status="failed",stage="build"),dict(id=9,name="ship",status="manual",stage="deploy")]
            if part == "/jobs/8/trace":
                return 200, "\x1b[31mfailed\x1b[0m " + self.token
            if part == "/jobs/9/play":
                self.played = True
                return 200, {"status": "running"}
            if part == "/jobs/8/retry":
                return 201, {"status": "pending"}
            if part.endswith("/merge"):
                assert body["sha"] == self.sha and body["auto_merge"] and self.approved and self.played
                if self.race_on_merge:
                    return 409, {"message": "Head SHA changed during merge"}
                self.merged = True
                return 200, {"state":"merged"}
        raise AssertionError("Unexpected endpoint: " + method + " " + path)


def init_repo(root):
    repo = root / "repo"
    repo.mkdir()
    def git(*args):
        return run(["git", *args], repo)
    git("init", "-q", "-b", "main")
    git("config", "user.name", "Forge tester")
    git("config", "user.email", "forge@example.invalid")
    git("config", "core.autocrlf", "false")
    files = {".github/pull_request_template.md":"GitHub review template", ".github/CODEOWNERS":"*.c @owner",
             ".gitlab/merge_request_templates/default.md":"GitLab review template"}
    for name, content in files.items():
        path = repo / name
        path.parent.mkdir(exist_ok=True, parents=True)
        path.write_text(content + "\n", encoding="utf-8")
    git("add", ".")
    git("commit", "-qm", "base")
    git("switch", "-qc", "feature")
    contents = "/* 控制器初始化 */\r\nint target = 1;\r\n/* 保留末行 */".encode("gbk")
    patch = b"diff --git a/src.c b/src.c\nnew file mode 100644\n--- /dev/null\n+++ b/src.c\n@@ -0,0 +1,3 @@\n"
    patch += b"+" + contents.replace(b"\n",b"\n+") + b"\n\\ No newline at end of file\n"
    for args in (["--check"],[],["--check","--reverse"]):
        run(["git","apply","--whitespace=nowarn",*args,"-"],repo,patch)
    git("add","src.c")
    git("commit","-qm","feature")
    sha = git("rev-parse", "HEAD").decode().strip()
    git("branch", "stack-top")
    git("switch", "-q", "stack-top")
    git("commit","--allow-empty","-qm","top")
    git("switch","-q","feature")
    return repo, sha, contents


def main():
    parser=argparse.ArgumentParser()
    parser.add_argument("--daemon", required=True, type=Path)
    parser.add_argument("--output", type=Path)
    args=parser.parse_args()
    executable=args.daemon.resolve()
    result={"providers":{}}
    with tempfile.TemporaryDirectory(prefix="loomgit-forge-") as d, crl_service() as distribution:
        root=Path(d)
        binary=root/executable.name
        shutil.copy2(executable,binary)
        result["daemonSha256"]=hashlib.sha256(binary.read_bytes()).hexdigest()
        ctx=certificate(root,distribution)
        extra=root/"second-ca"
        extra.mkdir()
        certificate(extra,distribution)
        repo,sha,original=init_repo(root)
        state=root/"state"
        env=dict(os.environ, LOOMGIT_STATE_DIR=str(state), LOOMGIT_FORGE_KEY=secrets.token_hex(32),
                 GIT_CONFIG_NOSYSTEM="1",
                 GIT_CONFIG_GLOBAL=os.devnull)
        for name in list(env):
            if name.lower() in ("http_proxy","https_proxy","all_proxy","no_proxy","git_ssl_cainfo"):
                del env[name]
        child=subprocess.Popen([str(binary)],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,env=env)
        events=[]
        count=0
        def rpc(op,err=False,**params):
            nonlocal count
            count+=1
            frame={"jsonrpc":"2.0","id":count,"method":op,"params":{"repoPath":str(repo),**params}}
            child.stdin.write(json.dumps(frame).encode()+b"\n")
            child.stdin.flush()
            while True:
                raw=child.stdout.readline()
                if not raw:
                    status=child.wait(timeout=10)
                    diagnostic=child.stderr.read()
                    events.append(diagnostic)
                    assert not any(token.encode() in diagnostic for token in tokens), "Daemon stderr disclosed a token"
                    raise RuntimeError(f"Daemon closed during {op}, exit=0x{status & 0xffffffff:08x}, stderr={diagnostic.decode('utf-8','replace')[-1200:]}")
                events.append(raw)
                reply=json.loads(raw)
                if reply.get("id")==count:
                    if err:
                        assert "error" in reply,(op,reply)
                        return reply["error"]["message"]
                    if "error" in reply:
                        raise AssertionError((op,reply["error"]))
                    return reply["result"]
        def forge(name,**params):
            return rpc("forge."+name,**params)
        tokens=[]
        try:
            rpc("repository.open")
            for idx,kind in enumerate(("gitlab","github")):
                server=Forge(kind,ctx,sha)
                tokens.append(server.token)
                try:
                    project="group/sub/repo" if kind=="gitlab" else "group/repo"
                    origin=server.origin+"/"+project+".git"
                    run(["git","remote","set-url","origin",origin] if idx else ["git","remote","add","origin",origin],repo)
                    forge("configureHost",provider=kind)
                    status=forge("status")
                    assert status["project"]==project and not status["authenticated"]
                    if kind=="github":
                        assert status["reviewers"]==["@owner"]
                    before=len(server.records)
                    message=forge("listRequests",err=True)
                    assert len(server.records)==before and any(s in message.lower() for s in ("cert","ssl","schannel","trust","证书")),message
                    key=f"http.{server.origin}/.sslCAInfo"
                    run(["git","config",key,str(root/"ca.pem")],repo)
                    if kind=="github":
                        auth=forge("authStart",clientId="loomgit-test")
                        assert auth["userCode"]=="TEST-CODE" and auth["verificationUri"]==server.origin+"/login/device"
                        forge("authPoll",deviceCode=auth["deviceCode"],clientId="loomgit-test")
                    else:
                        forge("authSave",token=server.token)
                    assert forge("status")["authenticated"] and forge("listRequests")["requests"]==[]
                    failure=forge("listRequests",state="invalid",err=True)
                    assert "422" in failure and all(t not in failure for t in (server.token,"ghp_fake123","glpat-fake456"))
                    req=forge("createRequest",title="Review",head="feature",base="main",squash=True,removeSourceBranch=True)
                    assert req["id"]==1
                    if kind=="github":
                        stacked=forge("syncStack",base="main",branches=["feature","stack-top"])
                        assert [r["base"] for r in stacked["requests"]]==["main","feature"]
                    detail=forge("inspectRequest",id=1)
                    assert detail["approvals"]["remaining"]==1 and detail["files"][0]["path"]=="src.c"
                    forge("comment",id=1,body="Review this line",path="src.c",line=2,sha=sha)
                    assert not forge("preflight",id=1,sha=sha,method="squash")["allowed"]
                    if kind=="gitlab":
                        assert not forge("inspectRequest",id=1)["blockingDiscussionsResolved"]
                        forge("resolveThread",id=1,thread="d1",resolved=True)
                        assert forge("inspectRequest",id=1)["blockingDiscussionsResolved"]
                    else:
                        note=detail["threads"][0]["notes"][0]
                        applied=forge("applySuggestion",id=1,path=note["path"],sha=note["sha"],line=note["line"],
                                      startLine=note["startLine"],suggestion=note["suggestion"])
                        expected=original.replace(b"int target = 1;", "int target = 2; /* 建议 */".encode("gbk"))
                        digest=hashlib.sha256(expected).hexdigest()
                        assert applied["sha256"]==digest
                        oid=run(["git","hash-object","--no-filters","--","src.c"],repo).strip()
                        assert oid==run(["git","hash-object","--stdin"],repo,expected).strip()
                        assert forge("applySuggestion",id=1,path="src.c",sha=sha,line=2,suggestion="stale",err=True)
                        result["suggestion"]={"encoding":"GBK","eol":"CRLF","finalNewline":False,"sha256":digest}
                    forge("review",id=1,event="APPROVE",sha=sha)
                    if kind == "github":
                        for case in ("withdrawal", "unsigned", "overflow"):
                            server.page_case = case
                            error = forge("mergeRequest", id=1, sha=sha, method="squash", maxPages=1, err=True)
                            assert not server.merged
                            expected = {"withdrawal": "Reviews", "unsigned": "Signed commits", "overflow": "page limit"}
                            assert expected[case] in error, error
                        server.page_case = None
                        result["protectionPagination"] = {"dismissedReview": 101, "unsignedCommit": 101,
                                                         "incompletePageLimitBlocked": True}
                    pipeline=forge("pipelines",id=1)["pipelines"][0]
                    assert pipeline["stages"][0]["jobs"][0]["id"]==8
                    if kind=="gitlab":
                        assert [s["name"] for s in pipeline["stages"]]==["build","deploy"]
                        forge("runJob",job=9)
                    log=forge("jobLog",job=8)["log"]
                    assert "failed" in log and "\x1b" not in log and server.token not in log
                    forge("retryJob",job=8)
                    forge("mergeRequest",id=1,sha="0"*40,method="squash",auto=True,err=True)
                    assert not server.merged
                    server.race_on_merge=True
                    assert "409" in forge("mergeRequest",id=1,sha=sha,method="squash",auto=True,err=True)
                    assert not server.merged
                    server.race_on_merge=False
                    forge("mergeRequest",id=1,sha=sha,method="squash",auto=True)
                    assert server.merged
                    if kind=="gitlab":
                        server.community=True
                        ce=forge("inspectRequest",id=1)["approvals"]
                        assert ce["required"]==0 and ce["rules"]==[] and ce["approvedBy"]==["owner"]
                    raw=b"".join(f.read_bytes() for f in state.rglob("*") if f.is_file())
                    assert server.token.encode() not in raw
                    pem=root/"ca.pem"
                    approved=pem.read_bytes()
                    pem.write_bytes(approved+(extra/"ca.pem").read_bytes())
                    assert "401" in forge("listRequests",err=True)
                    assert not forge("status")["authenticated"]
                    pem.write_bytes(approved)
                    assert forge("status")["authenticated"]
                    with forwarding_proxy(server) as (address,tunnels):
                        run(["git","config",f"http.{server.origin}/.proxy",address],repo)
                        assert not forge("status")["authenticated"]
                        assert "401" in forge("listRequests",err=True)
                        forge("authSave",token=server.token)
                        assert forge("listRequests")["requests"]
                        assert tunnels
                        server.bare=root/(kind+".git")
                        run(["git","clone","--bare",str(repo),str(server.bare)])
                        remote_sha=run(["git","-c","user.name=Fixture","-c","user.email=forge@example.invalid",
                                        "commit-tree",sha+"^{tree}","-p",sha,"-m",kind+" remote review"],server.bare).decode().strip()
                        remote_ref=("refs/pull/1/head" if kind=="github" else "refs/merge-requests/1/head")
                        run(["git","update-ref",remote_ref,remote_sha],server.bare)
                        if kind=="github": server.requests[1]["head"]["sha"]=remote_sha
                        else: server.requests[1]["sha"]=remote_sha
                        before=server.git_requests
                        checked=forge("checkoutRequest",id=1,sha=remote_sha)
                        assert checked["ref"]==remote_sha and server.git_requests>before
                        run(["git","cat-file","-e",remote_sha+"^{commit}"], repo)
                        before=server.git_requests
                        assert forge("checkoutRequest",id=1,sha=remote_sha)["ref"]==remote_sha
                        assert server.git_requests==before
                        run(["git","config",f"http.{server.origin}/.sslVerify","false"],repo)
                        status=forge("status")
                        assert status["tlsVerifyDisabled"] and not status["authenticated"]
                        assert "401" in forge("listRequests",err=True)
                        forge("authSave",token=server.token)
                        assert forge("listRequests")["requests"]
                    forge("authLogout")
                    assert not forge("status")["authenticated"]
                    assert not server.errors,server.errors
                    print(f"{kind}: verified {len(server.records)} HTTPS requests", flush=True)
                    result["providers"][kind]={"requests":len(server.records),"unknownCaRejected":True,
                                             "sslCAInfoAccepted":True,"changedCaWithheldToken":True,
                                             "changedProxyWithheldToken":True,"tlsDowngradeWithheldToken":True,
                                             "authorizedProxyTunnels":len(tunnels),"authenticatedGitRequests":server.git_requests,
                                             "staleMergeRejected":True,"merged":True,"project":project}
                finally:
                    server.close()
        finally:
            child.stdin.close()
            child.wait(timeout=30)
            log=b"".join(events)+child.stderr.read()
            assert all(t.encode() not in log for t in tokens)
        result["rpcCalls"]=count
        result["leakedTokens"]=0
    output=json.dumps(result,indent=2,ensure_ascii=False)+"\n"
    if args.output:
        args.output.write_text(output,encoding="utf-8")
    print(output)


if __name__=="__main__":
    main()
