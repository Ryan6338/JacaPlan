"""Shared file and signature format for the two desktop release workflows."""
import base64
import hashlib
import subprocess

# The keys are the existing self-updater targets. Each has a separate installer.
INSTALLERS = {
    "linux-x86_64": "linux-x86_64.deb",
    "linux-aarch64": "linux-aarch64.deb",
    "macos-aarch64": "macos-aarch64.pkg",
    "macos-x86_64": "macos-x86_64.pkg",
    "windows-x86_64.exe": "windows-x86_64-setup.exe",
}


def names(version):
    return {f"jacaplan-{version}-{suffix}" for suffix in (*INSTALLERS, *INSTALLERS.values())}


def public_der(encoded):
    # RFC 8410 SubjectPublicKeyInfo for a 32-byte Ed25519 public key.
    return bytes.fromhex("302a300506032b6570032100") + base64.b64decode(encoded, validate=True)


def check_key(key, public):
    actual = subprocess.check_output(["openssl", "pkey", "-in", key, "-pubout", "-outform", "DER"])
    if actual != public:
        raise SystemExit("Signing key does not match the public key embedded in the build.")


def message(name, digest):
    return name.encode("ascii") + b"\n" + base64.b64encode(digest) + b"\n"


def messages(folder, expected):
    if {path.name for path in folder.iterdir()} != expected:
        raise SystemExit("Expected one portable download and one installer per release platform.")
    for name in sorted(expected):
        binary = folder / name
        if binary.is_symlink() or not binary.is_file() or not 0 < binary.stat().st_size <= 512 * 1024**2:
            raise SystemExit(f"Invalid release file {name}")
        with binary.open("rb") as source:
            yield name, message(name, hashlib.file_digest(source, "sha256").digest())


def sign_message(key, payload, data):
    payload.write_bytes(data)
    return subprocess.check_output([
        "openssl", "pkeyutl", "-sign", "-rawin", "-inkey", key, "-in", payload,
    ])
