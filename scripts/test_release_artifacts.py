"""Exercise both signing paths with a disposable key and fixture downloads."""
import base64
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

import release_artifacts as artifacts

SCRIPTS = Path(__file__).resolve().parent


class DesktopSignatures(unittest.TestCase):
    def test_file_set_and_payload(self):
        names = artifacts.names("1.2.3")
        self.assertEqual(len(names), 10)
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            for name in names:
                (folder / name).write_bytes(b"app")
            for name, payload in artifacts.messages(folder, names):
                self.assertEqual(payload, name.encode("ascii") + b"\n" +
                                 base64.b64encode(hashlib.sha256(b"app").digest()) + b"\n")
            binary = folder / "jacaplan-1.2.3-windows-x86_64-setup.exe"
            extra = folder / "unexpected"
            extra.touch()
            with self.assertRaises(SystemExit):
                list(artifacts.messages(folder, names))
            extra.unlink()
            binary.rename(extra)
            with self.assertRaises(SystemExit):
                list(artifacts.messages(folder, names))
            extra.unlink()
            with self.assertRaises(SystemExit):
                list(artifacts.messages(folder, names))
            binary.touch()
            with self.assertRaises(SystemExit):
                list(artifacts.messages(folder, names))

    def test_release_paths_agree(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "Cargo.toml").write_text('[workspace.package]\nversion = "1.2.3"\n')
            (root / "CHANGELOG.md").write_text("# Changes\n## v1.2.3\nFixture\n")
            key = root / "private.pem"
            subprocess.run(["openssl", "genpkey", "-algorithm", "ED25519", "-out", key], check=True)
            der = subprocess.check_output(["openssl", "pkey", "-in", key, "-pubout", "-outform", "DER"])
            public = base64.b64encode(der[-32:]).decode("ascii")
            (root / "packaging").mkdir()
            (root / "packaging/desktop-release.pub").write_text(public)
            names = artifacts.names("1.2.3")
            for folder in ["draft", "tag"]:
                (root / folder).mkdir()
                for name in names:
                    (root / folder / name).write_bytes(name.encode())
            checksums = "".join(f"{hashlib.sha256(name.encode()).hexdigest()}  {name}\n" for name in names)
            (root / "checksums").write_text(checksums)
            env = dict(os.environ, GITHUB_REF_NAME="v1.2.3")
            command = [sys.executable, SCRIPTS / "release-tag.py"]
            tag = subprocess.check_output(command + ["prepare", "123", "checksums", key],
                                          cwd=root, env=env, text=True)
            (root / "manifest").write_text(json.dumps(json.loads(tag.splitlines()[-1])))
            subprocess.run(command + ["verify", "manifest", "tag"], cwd=root, env=env, check=True)
            env.update(JACAPLAN_UPDATE_SIGNING_KEY=key.read_text(), JACAPLAN_UPDATE_KEY=public)
            subprocess.run([sys.executable, SCRIPTS / "sign-updates.py", "draft", "1.2.3"],
                           cwd=root, env=env, check=True)
            for name in names:
                signature = name + ".sig"
                self.assertEqual((root / "draft" / signature).read_bytes(),
                                 (root / "tag" / signature).read_bytes())

            assets = []
            for file in (root / "tag").iterdir():
                assets.append(dict(name=file.name, state="uploaded", size=file.stat().st_size,
                                   digest="sha256:" + hashlib.sha256(file.read_bytes()).hexdigest()))
            self.assertEqual(len(assets), 20)
            latest = dict(tag_name="v1.2.3", draft=False, prerelease=False, assets=assets,
                          html_url="https://example.org/release")
            (root / "latest").write_text(json.dumps(latest))
            confirm = command + ["confirm", "latest", "tag"]
            subprocess.run(confirm, cwd=root, env=env, check=True)
            installer = root / "tag/jacaplan-1.2.3-macos-aarch64.pkg"
            installer.write_bytes(b"x" * installer.stat().st_size)
            failure = subprocess.run(confirm, cwd=root, env=env, capture_output=True, text=True)
            self.assertNotEqual(failure.returncode, 0)
            self.assertIn("digest mismatch", failure.stderr)


if __name__ == "__main__":
    unittest.main()
