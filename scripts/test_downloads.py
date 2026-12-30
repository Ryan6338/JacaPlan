"""Render the actual download controls against synthetic GitHub releases offline."""
from html import unescape
from html.parser import HTMLParser
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest
from urllib.parse import unquote, urljoin, urlsplit
from xml.etree import ElementTree

from release_artifacts import INSTALLERS, names

SITE = Path(__file__).resolve().parents[1] / "website"
CHROME = os.environ.get("CHROME") or shutil.which("google-chrome") or shutil.which("chromium")
RELEASES = "https://github.com/Ryan6338/JacaPlan/releases"
PREFIX = f"{RELEASES}/download/v1.2.3/jacaplan-1.2.3-"
ASSETS = [dict(name=name, state="uploaded", size=10, browser_download_url="https://invalid/")
          for name in names("1.2.3")]
PROBE = """
<script>
window.addEventListener('load', () => {
  const links = selector => [...document.querySelectorAll(selector)]
    .filter(link => !link.hidden).map(link => link.href).sort();
  const output = document.createElement('pre');
  output.id = 'downloads';
  output.textContent = JSON.stringify({
    hero: document.querySelector('.hero .button-primary').textContent,
    editor: links('.hero a.button-outline'),
    heading: document.querySelector('.download-heading h3').textContent,
    featured: links('#featured-installer > a'),
    alternative: links('#featured-installer p a'),
    guidance: document.querySelector('#featured-installer p')?.innerText || '',
    others: !document.querySelector('#other-installers').hidden,
    installers: links('#installers a'),
    portable: links('#portable a'),
    expanded: document.querySelector('#portable').open,
    note: !document.querySelector('#installer-note').hidden,
  });
  document.body.append(output);
});
</script>
"""

WARNING_PROBE = """
<script>
window.addEventListener('load', () => {
  const dialog = document.querySelector('.mac-download-dialog');
  const guide = document.querySelector('.mac-guide');
  const button = name => guide.querySelector('.mac-' + name);
  const clip = () => guide.querySelector('.mac-visual img').src.split('/').pop();
  const confirm = dialog.querySelector('.button-primary');
  const heading = confirm.querySelector('span');
  const subtext = confirm.querySelector('em');
  const results = {};
  document.querySelector('#portable').open = true;
  for (const link of document.querySelectorAll('a[data-platform]')) {
    const name = link.dataset.platform;
    // Exercise navigation without leaving the fixture or contacting GitHub.
    link.href = new URL('#' + name, location.href);
    const previous = location.hash;
    link.focus();
    link.click();
    const result = results[name] = { warned: dialog.open, direct: location.hash === '#' + name };
    if (!dialog.open) continue;
    result.message = dialog.querySelector('#mac-message').textContent;
    result.label = [heading.textContent, subtext.textContent];
    result.styled = getComputedStyle(subtext).fontStyle === 'italic' &&
      parseFloat(getComputedStyle(subtext).fontSize) < parseFloat(getComputedStyle(heading).fontSize) &&
      subtext.getBoundingClientRect().top >= heading.getBoundingClientRect().bottom;
    result.build = dialog.querySelector('#mac-build').textContent.trim();
    dialog.querySelector('.button-outline').click();
    result.cancelled = !dialog.open && !guide.open && location.hash === previous && document.activeElement === link;
    link.click();
    link.hash = 'resolved-' + name;
    confirm.click();
    result.confirmed = !dialog.open && guide.open && location.hash === link.hash;
    result.first = guide.querySelector('[data-clip]:not([hidden]) h3').textContent;
    result.start = button('back').disabled && guide.querySelector('.mac-fallback').hidden;
    button('next').click();
    button('back').click();
    result.back = clip();
    button('motion').click();
    result.still = clip();
    button('motion').click();
    result.steps = [];
    while (guide.open && result.steps.length <= 5) {
      result.steps.push(clip());
      button('next').click();
    }
    result.closed = !guide.open && location.hash === link.hash && document.activeElement === link;
  }
  const output = document.createElement('pre');
  output.id = 'downloads';
  output.textContent = JSON.stringify(results);
  document.body.append(output);
});
</script>
"""


ORIGIN = "https://jacaplan.com"


class SitePage(HTMLParser):
    def __init__(self):
        super().__init__()
        self.links = set()
        self.ids = set()
        self.canonicals = []
        self.meta = {}
        self.title = ""
        self.in_title = False

    def handle_starttag(self, tag, attrs):
        fields = dict(attrs)
        if "id" in fields:
            self.ids.add(fields["id"])
        if tag == "title":
            self.in_title = True
        if tag == "link" and fields.get("rel") == "canonical":
            self.canonicals.append(fields.get("href"))
        if tag == "meta":
            key = fields.get("property") or fields.get("name")
            self.meta[key] = fields.get("content")
            if key == "og:image":
                self.links.add(fields["content"])
        for name, value in attrs:
            if name not in ("src", "srcset", "href", "poster") or not value:
                continue
            for item in value.split(",") if name == "srcset" else [value]:
                self.links.add(item.split()[0])

    def handle_data(self, data):
        if self.in_title:
            self.title += data

    def handle_endtag(self, tag):
        if tag == "title":
            self.in_title = False


class Downloads(unittest.TestCase):
    def test_mac_media(self):
        for name in ("warning", "settings", "privacy", "allow", "installer"):
            with self.subTest(step=name):
                folder = SITE / "assets" / "mac-guide"
                animation = (folder / f"{name}.webp").read_bytes()
                self.assertEqual(animation[8:12], b"WEBP")
                self.assertGreater(animation.count(b"ANMF"), 1)
                # The ANIM chunk has a four-byte background and a two-byte loop count.
                offset = animation.index(b"ANIM") + 12
                self.assertEqual(animation[offset:offset+2], bytes(2))
                self.assertNotIn(b"ANIM", (folder / f"{name}-still.webp").read_bytes())

    def test_static_files(self):
        pages = {}
        expected = set()
        for path in SITE.rglob("*.html"):
            route = "/" + path.relative_to(SITE).as_posix().removesuffix("index.html")
            page = pages[route] = SitePage()
            page.feed(path.read_text(encoding="utf-8"))
            with self.subTest(route=route):
                self.assertFalse(route.startswith("/samples/"))
                if route == "/404.html":
                    self.assertEqual(page.meta.get("robots"), "noindex")
                    continue
                expected.add(ORIGIN + route)
                self.assertEqual(page.canonicals, [ORIGIN + route])
                self.assertEqual(page.meta["og:url"], ORIGIN + route)
                self.assertTrue(page.title and page.meta["description"])
                self.assertEqual(page.meta["og:title"], page.title)
                self.assertEqual(page.meta["og:description"], page.meta["description"])
                self.assertNotIn("noindex", page.meta.get("robots", ""))

        for route, page in pages.items():
            for link in page.links:
                url = urlsplit(urljoin(ORIGIN + route, link))
                if url.netloc != urlsplit(ORIGIN).netloc:
                    continue
                with self.subTest(page=route, link=link):
                    target = unquote(url.path)
                    if target in pages:
                        if url.fragment:
                            self.assertIn(unquote(url.fragment), pages[target].ids)
                    else:
                        path = (SITE / target.lstrip("/")).resolve()
                        self.assertTrue(path.is_relative_to(SITE) and path.is_file())
                        self.assertGreater(path.stat().st_size, 0)

        sitemap = ElementTree.parse(SITE / "sitemap.xml")
        ns = "{http://www.sitemaps.org/schemas/sitemap/0.9}"
        locations = [loc.text for loc in sitemap.findall(f"{ns}url/{ns}loc")]
        self.assertCountEqual(locations, expected)
        self.assertIn(f"Sitemap: {ORIGIN}/sitemap.xml",
                      (SITE / "robots.txt").read_text(encoding="utf-8").splitlines())

    def render(self, assets, tag="v1.2.3", *, pending=False, hints=None, probe=PROBE, **browser):
        release = dict(tag_name=tag, draft=False, prerelease=False, assets=assets)
        mock = f'async () => ({{ok: true, json: async () => ({json.dumps(release)})}})'
        if pending:
            mock = '() => new Promise(() => {})'
        elif assets is None:
            mock = 'async () => {throw Error("offline")}'
        # Keep the fallback tests independent of the OS running Chrome.
        properties = dict(userAgentData=None, platform="", userAgent="", maxTouchPoints=0)
        properties.update(browser)
        descriptors = {key: {"value": value} for key, value in properties.items()}
        hint_mock = ""
        if hints is not None:
            hint_mock = f"""
                navigator.userAgentData.getHighEntropyValues = async keys => {{
                  const hints = {json.dumps(hints)};
                  if (hints === 'blocked') throw new Error('Permission denied');
                  return Object.fromEntries(keys.map(key => [key, hints[key]]));
                }};
            """
        html = (SITE / "index.html").read_text(encoding="utf-8")
        html = html.replace("<head>", f'<head><base href="{SITE.as_uri()}/">'
                            f'<script>window.fetch = {mock};'
                            f'Object.defineProperties(navigator, {json.dumps(descriptors)});'
                            f'{hint_mock}</script>')
        with tempfile.TemporaryDirectory() as tmp:
            page = Path(tmp) / "index.html"
            page.write_text(html.replace("</body>", probe + "</body>"), encoding="utf-8")
            result = subprocess.run([
                CHROME, "--headless", "--disable-background-networking", "--disable-component-update",
                "--no-first-run", "--no-default-browser-check", f"--user-data-dir={tmp}/profile",
                "--dump-dom", page.as_uri(),
            ], check=True, capture_output=True, encoding="utf-8", timeout=30)
        probe = re.search(r'<pre id="downloads">([^<]+)</pre>', result.stdout)
        self.assertIsNotNone(probe, "The download controls did not render")
        return json.loads(unescape(probe[1]))

    def test_mac_download_warning(self):
        for system in ("macOS", "Windows"):
            results = self.render(ASSETS, probe=WARNING_PROBE, userAgentData={"platform": system},
                                  hints={"architecture": "arm", "bitness": "64"})
            self.assertEqual(set(results), set(INSTALLERS) | set(INSTALLERS.values()))
            for name, state in results.items():
                with self.subTest(system=system, download=name):
                    if not name.startswith("macos-"):
                        self.assertEqual(state, {"warned": False, "direct": True})
                        continue
                    self.assertTrue(state["warned"] and not state["direct"])
                    self.assertTrue(state["cancelled"] and state["confirmed"])
                    self.assertIn("Apple silicon" if "aarch64" in name else "Intel", state["build"])
                    self.assertEqual(state["message"], "Because our app is currently unverified, you must "
                                     "approve the installation. The instructions will appear when you press "
                                     "continue download.")
                    self.assertEqual(state["label"], ["Continue download", "and Show instructions"])
                    self.assertTrue(state["styled"] and state["start"] and state["closed"])
                    self.assertEqual(state["back"], "warning.webp")
                    self.assertEqual(state["still"], "warning-still.webp")
                    clips = ["warning.webp", "settings.webp", "privacy.webp", "allow.webp"]
                    if name.endswith(".pkg"):
                        self.assertEqual(state["first"], "Open the installer")
                        clips.append("installer.webp")
                    else:
                        self.assertEqual(state["first"], "Open the portable app")
                    self.assertEqual(state["steps"], clips)

    def test_mac_release_fallback_keeps_guide(self):
        state = self.render(None, probe="""
<script>
window.addEventListener('load', () => {
  const guide = document.querySelector('.mac-guide');
  const tabs = [];
  window.open = (...args) => tabs.push(args);
  document.querySelector('[data-platform="macos-aarch64.pkg"]').click();
  document.querySelector('.mac-download-dialog .button-primary').click();
  const visible = guide.open && !guide.querySelector('.mac-fallback').hidden;
  guide.querySelector('.mac-close').click();
  document.querySelector('.mac-help').click();
  const reopened = guide.open && guide.querySelector('.mac-fallback').hidden;
  const output = document.createElement('pre');
  output.id = 'downloads';
  output.textContent = JSON.stringify({tabs, visible, reopened});
  document.body.append(output);
});
</script>
""")
        self.assertTrue(state["visible"] and state["reopened"])
        self.assertEqual(state["tabs"], [[RELEASES + "/latest", "_blank", "noopener"]])

    def test_installers_first_then_portable(self):
        state = self.render(ASSETS)
        self.assertEqual(state["installers"], sorted(PREFIX + s for s in INSTALLERS.values()))
        self.assertEqual(state["portable"], sorted(PREFIX + s for s in INSTALLERS))
        self.assertEqual(state["heading"], "Installers")
        self.assertEqual(state["hero"], "Download JacaPlan")
        self.assertEqual(state["editor"], ["https://app.jacaplan.com/"])
        self.assertFalse(state["featured"] or state["others"])
        self.assertFalse(state["expanded"] or state["note"])

    def test_desktop_installers(self):
        for system, browser in (
            ("Windows", dict(userAgentData={"platform": "Windows"})),
            ("macOS", dict(platform="MacIntel")),
            ("Linux", dict(userAgent="Mozilla/5.0 (X11; Linux x86_64)")),
        ):
            with self.subTest(system=system):
                state = self.render(ASSETS, **browser)
                self.assertEqual(state["hero"], f"Download for {system}")
                self.assertEqual(state["editor"], ["https://app.jacaplan.com/"])
                title = f"Download for {system}"
                if system == "Linux":
                    title += " Debian & Ubuntu"
                self.assertEqual(state["heading"], title)
                self.assertTrue(state["others"])
                featured = [PREFIX + s for s in INSTALLERS.values() if s.startswith(system.lower() + "-")]
                self.assertEqual(state["featured"], sorted(featured))
                self.assertFalse(state["alternative"])
                self.assertEqual(sorted(state["featured"] + state["installers"]),
                                 sorted(PREFIX + s for s in INSTALLERS.values()))
                self.assertEqual(state["portable"], sorted(PREFIX + s for s in INSTALLERS))
                self.assertFalse(state["expanded"] or state["note"])

    def test_matching_processor_is_primary(self):
        for system, platform, architecture, primary, other in (
            ("macOS", "MacIntel", "arm", "macos-aarch64.pkg", "macos-x86_64.pkg"),
            ("macOS", "MacIntel", "x86", "macos-x86_64.pkg", "macos-aarch64.pkg"),
            ("Linux", "Linux x86_64", "arm", "linux-aarch64.deb", "linux-x86_64.deb"),
            ("Linux", "Linux x86_64", "x86", "linux-x86_64.deb", "linux-aarch64.deb"),
        ):
            with self.subTest(system=system, architecture=architecture):
                state = self.render(ASSETS, platform=platform, userAgentData={"platform": system},
                                    hints={"architecture": architecture, "bitness": "64"})
                self.assertEqual(state["featured"], [PREFIX + primary])
                self.assertEqual(state["alternative"], [PREFIX + other])
                self.assertEqual(len(state["installers"]), 3)
                self.assertEqual(len(state["portable"]), 5)
        arm = self.render(ASSETS, platform="Linux aarch64")
        self.assertEqual(arm["featured"], [PREFIX + "linux-aarch64.deb"])

    def test_uncertain_processor_preserves_both_choices(self):
        for system, hints, help_text in (
            ("macOS", "blocked", "About This Mac"),
            ("macOS", {}, "About This Mac"),
            ("Linux", {"architecture": "arm", "bitness": "32"}, "uname -m"),
            ("Linux", {"architecture": "x86"}, "uname -m"),
            ("Linux", {"architecture": "riscv", "bitness": "64"}, "uname -m"),
        ):
            with self.subTest(system=system, hints=hints):
                state = self.render(ASSETS, userAgentData={"platform": system}, hints=hints)
                self.assertEqual(len(state["featured"]), 2)
                self.assertFalse(state["alternative"])
                self.assertIn(help_text, state["guidance"])

    def test_missing_processor_build_never_promotes_other_build(self):
        assets = [a for a in ASSETS if not a["name"].endswith("macos-aarch64.pkg")]
        state = self.render(assets, userAgentData={"platform": "macOS"},
                            hints={"architecture": "arm", "bitness": "64"})
        self.assertFalse(state["featured"])
        self.assertEqual(state["alternative"], [PREFIX + "macos-x86_64.pkg"])
        self.assertTrue(state["note"] and state["expanded"])

    def test_unsupported_systems_keep_all_installers(self):
        for browser in (
            dict(userAgentData={"platform": "Chrome OS"}, platform="Linux x86_64"),
            dict(userAgentData={"platform": "Linux", "mobile": True}),
            dict(platform="Linux armv8l", userAgent="Mozilla/5.0 (Linux; Android 14)"),
            dict(platform="MacIntel", maxTouchPoints=5),
            dict(platform="FreeBSD amd64"),
        ):
            with self.subTest(browser=browser):
                state = self.render(ASSETS, **browser)
                self.assertEqual(state["installers"], sorted(PREFIX + s for s in INSTALLERS.values()))
                self.assertFalse(state["featured"] or state["others"])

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
        windows = self.render(assets, platform="Win32")
        self.assertEqual(windows, partial)
        mac = self.render(assets, platform="MacIntel")
        self.assertEqual(mac["featured"], partial["installers"])
        self.assertFalse(mac["others"] or mac["installers"])
        self.assertTrue(mac["expanded"] and mac["note"])

    def test_offline_and_invalid_tag_use_html_fallback(self):
        for assets in (None, []):
            state = self.render(assets, "v1.2.3/other")
            self.assertEqual(state["installers"], [RELEASES + "/latest"] * 5)
            self.assertEqual(state["portable"], [RELEASES + "/latest"] * 5)
        windows = self.render(None, platform="Win32")
        self.assertEqual(windows["featured"], [RELEASES + "/latest"])
        self.assertEqual(windows["installers"], [RELEASES + "/latest"] * 4)
        self.assertEqual(windows, self.render(None, platform="Win32", pending=True))


if __name__ == "__main__":
    unittest.main()
