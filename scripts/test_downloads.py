"""Render the actual download controls against synthetic GitHub releases offline."""
from html.parser import HTMLParser
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest
from urllib.parse import urlsplit

SITE = Path(__file__).resolve().parents[1] / "website"
CHROME = os.environ.get("CHROME") or shutil.which("google-chrome") or shutil.which("chromium")
RELEASES = "https://github.com/Ryan6338/JacaPlan/releases"
# Keep release fixtures independent of which desktop builds are currently published.
INSTALLERS = {
    "linux-x86_64": "linux-x86_64.deb",
    "linux-aarch64": "linux-aarch64.deb",
    "macos-aarch64": "macos-aarch64.pkg",
    "macos-x86_64": "macos-x86_64.pkg",
    "windows-x86_64.exe": "windows-x86_64-setup.exe",
}
PROBE = """
<script>
window.addEventListener('load', () => {
  const links = selector => [...document.querySelectorAll(selector)]
    .filter(link => !link.hidden).map(link => link.href).sort();
  const output = document.createElement('pre');
  output.id = 'downloads';
  output.textContent = JSON.stringify({
    installers: links('#installers a'),
    portable: links('#portable a'),
    expanded: document.querySelector('#portable').open,
    note: !document.querySelector('#installer-note').hidden,
  });
  document.body.append(output);
});
</script>
"""


class LocalFiles(HTMLParser):
    def __init__(self):
        super().__init__()
        self.paths = set()

    def handle_starttag(self, tag, attrs):
        for name, value in attrs:
            if name not in ("src", "srcset", "href") or not value:
                continue
            for item in value.split(",") if name == "srcset" else [value]:
                url = urlsplit(item.split()[0])
                if not url.scheme and not url.netloc and url.path not in ("", "/"):
                    self.paths.add(url.path.lstrip("/"))


class Downloads(unittest.TestCase):
    def test_static_files(self):
        for page in ("index.html", "404.html"):
            files = LocalFiles()
            files.feed((SITE / page).read_text(encoding="utf-8"))
            for relative in files.paths:
                with self.subTest(page=page, file=relative):
                    path = (SITE / relative).resolve()
                    self.assertTrue(path.is_relative_to(SITE) and path.is_file())
                    self.assertGreater(path.stat().st_size, 0)

    def render(self, assets, tag="v1.2.3"):
        release = dict(tag_name=tag, draft=False, prerelease=False, assets=assets)
        mock = f'async () => ({{ok: true, json: async () => ({json.dumps(release)})}})'
        if assets is None:
            mock = 'async () => {throw Error("offline")}'
        html = (SITE / "index.html").read_text(encoding="utf-8")
        html = html.replace("<head>", f'<head><base href="{SITE.as_uri()}/">'
                            f'<script>window.fetch = {mock};</script>')
        with tempfile.TemporaryDirectory() as tmp:
            page = Path(tmp) / "index.html"
            page.write_text(html.replace("</body>", PROBE + "</body>"), encoding="utf-8")
            result = subprocess.run([
                CHROME, "--headless", "--disable-background-networking", "--disable-component-update",
                "--no-first-run", "--no-default-browser-check", f"--user-data-dir={tmp}/profile",
                "--dump-dom", page.as_uri(),
            ], check=True, capture_output=True, encoding="utf-8", timeout=30)
        probe = re.search(r'<pre id="downloads">([^<]+)</pre>', result.stdout)
        self.assertIsNotNone(probe, "The download controls did not render")
        return json.loads(probe[1])

    def test_installers_first_then_portable(self):
        assets = [dict(name="jacaplan-1.2.3-" + suffix, state="uploaded", size=10,
                       browser_download_url="https://invalid/")
                  for suffix in (*INSTALLERS, *INSTALLERS.values())]
        state = self.render(assets)
        prefix = f"{RELEASES}/download/v1.2.3/jacaplan-1.2.3-"
        self.assertEqual(state["installers"], sorted(prefix + s for s in INSTALLERS.values()))
        self.assertEqual(state["portable"], sorted(prefix + s for s in INSTALLERS))
        self.assertFalse(state["expanded"] or state["note"])

    def test_portable_only_and_incomplete_installer(self):
        assets = [dict(name="jacaplan-1.2.3-" + s, state="uploaded", size=10) for s in INSTALLERS]
        assets.append(dict(name="jacaplan-1.2.3-linux-x86_64.deb", state="starter", size=0))
        state = self.render(assets)
        self.assertEqual(state["installers"], [])
        self.assertTrue(state["expanded"] and state["note"])
        self.assertEqual(len(state["portable"]), 5)
        assets.append(dict(name="jacaplan-1.2.3-macos-aarch64.pkg", state="uploaded", size=10))
        partial = self.render(assets)
        self.assertEqual(partial["installers"], [
            f"{RELEASES}/download/v1.2.3/jacaplan-1.2.3-macos-aarch64.pkg"
        ])
        self.assertTrue(partial["expanded"] and partial["note"])

    def test_offline_and_invalid_tag_use_html_fallback(self):
        for assets in (None, []):
            state = self.render(assets, "v1.2.3/other")
            self.assertEqual(state["installers"], [RELEASES + "/latest"] * 5)
            self.assertEqual(state["portable"], [RELEASES + "/latest"] * 5)


if __name__ == "__main__":
    unittest.main()
