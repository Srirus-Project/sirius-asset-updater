#!/usr/bin/env python3
"""Extract and verify an archive, then run offline startup/authentication checks."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import socket
import subprocess
import tarfile
import tempfile
import time
import urllib.error
import urllib.request
import zipfile

p = argparse.ArgumentParser()
p.add_argument("archive", type=Path)
a = p.parse_args()
with tempfile.TemporaryDirectory() as tmp:
    dest = Path(tmp)
    if a.archive.suffix == ".zip":
        with zipfile.ZipFile(a.archive) as z:
            z.extractall(dest)
    else:
        with tarfile.open(a.archive) as t:
            t.extractall(dest, filter="data")
    folders = list(dest.iterdir())
    assert len(folders) == 1 and folders[0].is_dir()
    root = folders[0]
    m = json.loads((root / "release-manifest.json").read_text())
    actual = {f.relative_to(root).as_posix() for f in root.rglob("*") if f.is_file()}
    assert actual == set(m["files"]) | {"release-manifest.json"}
    for f, digest in m["files"].items():
        assert hashlib.sha256((root / f).read_bytes()).hexdigest() == digest, f
    assert not any(f.startswith(("downloads/", "exports/", "tests/", ".git/")) for f in actual)
    exe = root / (m["name"] + (".exe" if os.name == "nt" else ""))
    env = os.environ.copy()
    for k in list(env):
        if k.startswith("SIRIUS_"):
            del env[k]
    env.update(SIRIUS_API_TOKEN="smoke-public-token", SIRIUS_INTERNAL_TOKEN="smoke-internal-token",
               SIRIUS_CDN_USERNAME="smoke-user", SIRIUS_CDN_CREDENTIAL="smoke-password")
    version = subprocess.run([str(exe), "--version"], cwd=root, env=env, check=True, capture_output=True, timeout=15)
    assert version.stdout.decode().strip() == m["name"] + " " + m["version"]
    if m["name"] == "sirius-asset-updater":
        (root / "sirius-asset-config.yaml").write_text((root / "sirius-asset-config.example.yaml").read_text())
        subprocess.run([str(exe), "--help"], cwd=root, env=env, check=True, capture_output=True, timeout=15)
        check = subprocess.run([str(exe), "check"], cwd=root, env=env, check=True, capture_output=True, timeout=15)
        assert json.loads(check.stdout)["ready"]
        assert {"storage-config.example.yaml", "publish-config.example.yaml", "LICENSE-libdeflate", "LICENSE-libwebp", "LICENSE-opendal", "NOTICE-opendal"} <= actual
        export = root / "synthetic-export"
        (export / "00000").mkdir(parents=True)
        payload = b"synthetic publication smoke"
        (export / "00000" / "payload.bin").write_bytes(payload)
        resource = {"source": "synthetic.bundle", "source_sha256": "a" * 64,
                    "output_directory": "00000", "objects": 0, "selected_objects": 0,
                    "skipped_objects": 0, "errors": [], "outputs": [{"path": "payload.bin",
                    "kind": "binary", "bytes": len(payload), "sha256": hashlib.sha256(payload).hexdigest()}]}
        (export / "resources.jsonl").write_text(json.dumps(resource) + "\n")
        summary = {"schema_version": 4, "region": "jp", "platform": "iOS", "complete": True,
                   "retained": True, "full_catalog": True, "full_export": True, "input_files": 1,
                   "catalog_files": 1, "unity_objects": 0, "catalog_sha256": "b" * 64,
                   "succeeded": 1, "failed": 0, "output_files": 1, "output_bytes": len(payload),
                   "payloads": {"binary": 1}}
        (export / "summary.json").write_text(json.dumps(summary))
        destination = root / "synthetic-published"
        publish = {"input": str(export), "region": "jp", "storage": {"providers": [
            {"name": "local", "backend": {"type": "local", "directory": str(destination)}}]}}
        config_file = root / "publish-config.yaml"
        config_file.write_text(json.dumps(publish))
        result = subprocess.run([str(exe), "publish", str(config_file)], cwd=root, env=env,
                                check=True, capture_output=True, timeout=30)
        receipt = json.loads(result.stdout)
        published = destination / receipt["providers"][0]["prefix"]
        assert receipt["files"] == 3 and not receipt["local_removed"]
        assert (published / "00000" / "payload.bin").read_bytes() == payload
        assert (published / "complete.json").is_file() and export.exists()
    else:
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        config = (root / "sirius-api-config.example.yaml").read_text().replace("127.0.0.1:9999", f"127.0.0.1:{port}")
        (root / "sirius-api-config.yaml").write_text(config)
        proc = subprocess.Popen([str(exe)], cwd=root, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
        def request(path, token=None):
            req = urllib.request.Request(f"http://127.0.0.1:{port}" + path)
            if token:
                req.add_header("Authorization", "Bearer " + token)
            try:
                with urllib.request.urlopen(req, timeout=2) as response:
                    return response.status, json.load(response)
            except urllib.error.HTTPError as error:
                return error.code, None
        try:
            for _ in range(100):
                if proc.poll() is not None:
                    raise RuntimeError(proc.stderr.read().decode())
                try:
                    code, health = request("/health")
                    break
                except (OSError, urllib.error.URLError):
                    time.sleep(0.1)
            else:
                raise RuntimeError("Packaged server did not start")
            assert code == 200 and health["version"] == m["version"]
            assert request("/internal/v1/protocol")[0] == 401
            assert request("/internal/v1/protocol", env["SIRIUS_API_TOKEN"])[0] == 401
            code, protocol = request("/internal/v1/protocol", env["SIRIUS_INTERNAL_TOKEN"])
            assert code == 200 and protocol["codec"] == "native"
        finally:
            proc.terminate()
            try:
                proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()
    if m["name"] == "sirius-asset-updater":
        regional = json.loads((root / "docs/examples/en.yaml").read_text().split("\n", 1)[1])
        regional.update(internal_token_env="SIRIUS_INTERNAL_TOKEN", refresh_token_env="SIRIUS_API_TOKEN")
        # Global examples use anonymous CDN roots: no CDN secret is needed for readiness.
        assert all(auth == {"authorization": "none"} for auth in regional["cdn_roots"].values())
        (root / "sirius-asset-config.yaml").write_text(json.dumps(regional))
        check = subprocess.run([str(exe), "check"], cwd=root, env=env, check=True, capture_output=True, timeout=15)
        assert json.loads(check.stdout)["ready"]
        regional["region"] = "cn"
        (root / "sirius-asset-config.yaml").write_text(json.dumps(regional))
        check = subprocess.run([str(exe), "check"], cwd=root, env=env, capture_output=True, timeout=15)
        assert check.returncode != 0 and b"cn is reserved" in check.stderr
    print(f"Archive hashes, runtime files and offline startup passed: {m['name']} {m['version']} ({m['target']})")
