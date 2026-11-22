#!/usr/bin/env python3
"""Fetch a Tart image from ghcr.io fast, then hand it to `tart pull` locally
(naru task 3004, docs/vm.md).

`tart pull` reads every layer over one HTTP/2 connection, and on a lossy link
one connection to ghcr's CDN tops out near 1 MB/s (31.7 GB = ~12 h). Separate
TCP connections are not capped together, so this downloads the blobs with
parallel `curl -4` (each checked against its sha256) into a cache directory,
serves them as a minimal read-only OCI registry on 127.0.0.1, runs
`tart pull --insecure` against it, and clones the result into a local VM.

usage: scripts/vm/fetch-image.py [--image ghcr.io/owner/repo:tag]
                                 [--name naru-golden-gate-base] [--jobs 16]
                                 [--keep-blobs]
"""
import argparse
import hashlib
import http.server
import json
import os
import shutil
import subprocess
import sys
import threading
import urllib.request
from concurrent.futures import ThreadPoolExecutor, as_completed

ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
ap.add_argument("--image", default="ghcr.io/cirruslabs/macos-golden-gate-base:latest")
ap.add_argument("--name", default="naru-golden-gate-base", help="local VM to clone the image into")
ap.add_argument("--jobs", type=int, default=16)
ap.add_argument("--keep-blobs", action="store_true", help="keep the downloaded blobs after the clone")
args = ap.parse_args()

registry, _, rest = args.image.partition("/")
repo, _, tag = rest.rpartition(":")
if registry != "ghcr.io" or not repo or not tag:
    sys.exit("fetch-image: --image must look like ghcr.io/<owner>/<repo>:<tag>")

vm_dir = os.environ.get("NARU_VM_DIR", os.path.expanduser("~/.naru-vm"))
blob_dir = os.path.join(vm_dir, "blobs", repo.replace("/", "_"))
os.makedirs(blob_dir, exist_ok=True)


def token():
    url = f"https://ghcr.io/token?scope=repository:{repo}:pull"
    with urllib.request.urlopen(url, timeout=30) as r:
        return json.load(r)["token"]


def get_manifest():
    req = urllib.request.Request(
        f"https://ghcr.io/v2/{repo}/manifests/{tag}",
        headers={"Authorization": f"Bearer {token()}",
                 "Accept": "application/vnd.oci.image.manifest.v1+json"})
    with urllib.request.urlopen(req, timeout=60) as r:
        return r.read()


def sha256_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return "sha256:" + h.hexdigest()


def fetch_blob(digest, size):
    path = os.path.join(blob_dir, digest.replace(":", "_"))
    if os.path.exists(path) and os.path.getsize(path) == size:
        return path  # verified when it was written
    part = path + ".part"
    for attempt in range(5):
        if os.path.exists(part) and os.path.getsize(part) > size:
            os.remove(part)  # can't resume past the end
        # -C - resumes a partial file; the bearer token is fetched fresh per try.
        rc = subprocess.run(
            ["curl", "-4", "-sS", "-L", "--fail", "-C", "-", "--retry", "3",
             "--speed-limit", "20000", "--speed-time", "60",
             "-H", f"Authorization: Bearer {token()}", "-o", part,
             f"https://ghcr.io/v2/{repo}/blobs/{digest}"]).returncode
        if rc == 0 and os.path.getsize(part) == size:
            if sha256_file(part) == digest:
                os.rename(part, path)
                return path
            os.remove(part)  # corrupt: start this blob over
    raise RuntimeError(f"{digest}: failed after 5 attempts")


manifest_bytes = get_manifest()
manifest = json.loads(manifest_bytes)
blobs = [manifest["config"]] + manifest["layers"]
total = sum(b["size"] for b in blobs)
print(f"fetch-image: {args.image}: {len(blobs)} blobs, {total / 1e9:.1f} GB", flush=True)
done = 0
with ThreadPoolExecutor(args.jobs) as pool:
    futures = {pool.submit(fetch_blob, b["digest"], b["size"]): b for b in blobs}
    for fut in as_completed(futures):
        try:
            fut.result()
        except Exception:
            pool.shutdown(cancel_futures=True)  # don't wait for the rest of 30 GB
            raise
        done += futures[fut]["size"]
        print(f"fetch-image: {done / total:6.1%} ({done / 1e9:.1f} GB)", flush=True)


class Registry(http.server.BaseHTTPRequestHandler):
    """Just enough of the OCI distribution API for `tart pull`."""

    def log_message(self, *a):
        pass

    def do_HEAD(self):
        self.serve(body=False)

    def do_GET(self):
        self.serve(body=True)

    def serve(self, body):
        p = self.path.split("?")[0]
        if p in ("/v2", "/v2/"):
            return self.reply(200, b"{}", "application/json", body)
        if p == f"/v2/{repo}/manifests/{tag}" or p == f"/v2/{repo}/manifests/" + \
                "sha256:" + hashlib.sha256(manifest_bytes).hexdigest():
            return self.reply(200, manifest_bytes, manifest["mediaType"], body,
                              {"Docker-Content-Digest": "sha256:" + hashlib.sha256(manifest_bytes).hexdigest()})
        prefix = f"/v2/{repo}/blobs/"
        if p.startswith(prefix):
            path = os.path.join(blob_dir, p[len(prefix):].replace(":", "_"))
            if os.path.isfile(path):
                return self.send_file(path, body)
        self.reply(404, b'{"errors":[{"code":"NOT_FOUND"}]}', "application/json", body)

    def reply(self, code, data, ctype, body, extra=None):
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(data)))
        for k, v in (extra or {}).items():
            self.send_header(k, v)
        self.end_headers()
        if body:
            self.wfile.write(data)

    def send_file(self, path, body):
        size = os.path.getsize(path)
        start, end = 0, size - 1
        rng = self.headers.get("Range")
        if rng and rng.startswith("bytes="):
            a, _, b = rng[6:].partition("-")
            try:
                if a:
                    start, end = int(a), min(int(b) if b else size - 1, size - 1)
                else:  # bytes=-N: the last N bytes
                    start, end = max(size - int(b), 0), size - 1
            except ValueError:
                start, end = size, size  # malformed: unsatisfiable below
            if start >= size or start > end:
                self.send_response(416)
                self.send_header("Content-Range", f"bytes */{size}")
                self.send_header("Content-Length", "0")
                self.end_headers()
                return
            self.send_response(206)
            self.send_header("Content-Range", f"bytes {start}-{end}/{size}")
        else:
            self.send_response(200)
        self.send_header("Content-Type", "application/octet-stream")
        self.send_header("Content-Length", str(end - start + 1))
        self.send_header("Accept-Ranges", "bytes")
        self.end_headers()
        if not body:
            return
        with open(path, "rb") as f:
            f.seek(start)
            left = end - start + 1
            while left > 0:
                chunk = f.read(min(1 << 20, left))
                if not chunk:
                    break
                self.wfile.write(chunk)
                left -= len(chunk)


server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Registry)
threading.Thread(target=server.serve_forever, daemon=True).start()
local = f"127.0.0.1:{server.server_address[1]}/{repo}:{tag}"
print(f"fetch-image: tart pull --insecure {local}", flush=True)
try:
    subprocess.run(["tart", "pull", "--insecure", local], check=True)
    existing = json.loads(subprocess.run(["tart", "list", "--format", "json"], check=True,
                                         capture_output=True, text=True).stdout)
    if any(v["Name"] == args.name for v in existing):
        subprocess.run(["tart", "delete", args.name], check=True)
    subprocess.run(["tart", "clone", local, args.name], check=True)
finally:
    server.shutdown()
    # The mirror's name (a random port) is only valid while this script runs;
    # the local VM keeps the image. Delete it even on failure: it is ~38 GB.
    subprocess.run(["tart", "delete", local], check=False, capture_output=True)
if not args.keep_blobs:
    shutil.rmtree(blob_dir)
print(f"fetch-image: local VM {args.name} holds {args.image}", flush=True)
