"""Authorise a reviewed Actions build locally and verify it before publication."""
import base64
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import tomllib

import release_artifacts as artifacts

VERSION = tomllib.loads(Path("Cargo.toml").read_text())["workspace"]["package"]["version"]
TAG = f"v{VERSION}"
NAMES = artifacts.names(VERSION)
PUBLIC = artifacts.public_der(Path("packaging/desktop-release.pub").read_text().strip())


def require(ok, error):
    if not ok:
        raise SystemExit(error)


def prepare(run, checksums, key):
    require(re.fullmatch("[1-9][0-9]*", run), "Invalid Actions run ID")
    artifacts.check_key(key, PUBLIC)
    entries = [line.split() for line in Path(checksums).read_text().splitlines()]
    require(len(entries) == len(NAMES) and all(len(row) == 2 for row in entries)
            and {row[1] for row in entries} == NAMES, "Missing or unexpected release files")
    signed = {}
    with tempfile.TemporaryDirectory() as folder:
        payload = Path(folder) / "message"
        for digest, name in entries:
            require(re.fullmatch("[0-9a-f]{64}", digest), "Invalid SHA-256 digest")
            signature = artifacts.sign_message(key, payload, artifacts.message(name, bytes.fromhex(digest)))
            signed[name] = base64.b64encode(signature).decode("ascii")
    print(f"JacaPlan {TAG}\n")
    print(json.dumps({"run": int(run), "signatures": signed}, sort_keys=True))


def load_signatures(path):
    require(os.environ["GITHUB_REF_NAME"] == TAG, "Tag does not match Cargo.toml")
    manifest = json.loads(Path(path).read_text())
    require(type(manifest["run"]) is int and manifest["run"] > 0, "Invalid run ID")
    require(set(manifest["signatures"]) == NAMES, "Missing or unexpected release signatures")
    return manifest


def verify(manifest, folder):
    with tempfile.TemporaryDirectory() as tmp:
        key = Path(tmp) / "public.der"
        key.write_bytes(PUBLIC)
        payload = Path(tmp) / "message"
        for name, data in artifacts.messages(folder, NAMES):
            encoded = manifest["signatures"][name]
            payload.write_bytes(data)
            signature = folder / (name + ".sig")
            signature.write_bytes(base64.b64decode(encoded, validate=True))
            subprocess.run(["openssl", "pkeyutl", "-verify", "-pubin", "-keyform", "DER",
                            "-inkey", key, "-rawin", "-in", payload, "-sigfile", signature], check=True)
    notes = Path("CHANGELOG.md").read_text(encoding="utf-8").split(f"\n## {TAG}\n", 1)
    require(len(notes) == 2 and notes[1].split("\n## ", 1)[0].strip(), "Missing release notes")
    Path("notes.md").write_text(notes[1].split("\n## ", 1)[0].strip() + "\n", encoding="utf-8")


def confirm(path, folder):
    latest = json.loads(Path(path).read_text())
    require(latest["tag_name"] == TAG and not latest["draft"] and not latest["prerelease"],
            "Latest release does not match the stable tag")
    expected = NAMES | {name + ".sig" for name in NAMES}
    require(len(latest["assets"]) == len(expected)
            and {a["name"] for a in latest["assets"]} == expected, "Incorrect release assets")
    for asset in latest["assets"]:
        file = folder / asset["name"]
        require(asset["state"] == "uploaded" and file.stat().st_size == asset["size"],
                f"Upload incomplete for {file.name}")
        with file.open("rb") as source:
            digest = hashlib.file_digest(source, "sha256").hexdigest()
        require(asset["digest"] == "sha256:" + digest, f"Upload digest mismatch for {file.name}")
    print(f"Verified {TAG} as latest with all {len(expected)} assets at {latest['html_url']}")


if __name__ == "__main__":
    command, *args = sys.argv[1:]
    if command == "prepare":
        prepare(*args)
    elif command == "check":
        print(load_signatures(*args)["run"])
    elif command == "verify":
        verify(load_signatures(args[0]), Path(args[1]))
    elif command == "confirm":
        confirm(args[0], Path(args[1]))
    else:
        raise SystemExit("Expected prepare, check, verify or confirm")
