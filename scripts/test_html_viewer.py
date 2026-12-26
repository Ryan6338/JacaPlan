"""Check offline HTML geometry with a built CLI and a local Chromium browser."""

import datetime as dt
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
CLI = os.environ.get("JACAPLAN_CLI", ROOT / "target/debug/jacaplan-cli")
CHROME = os.environ.get("CHROME") or shutil.which("google-chrome") or shutil.which("chromium")

# Inspect actual rendered elements, independently of the viewer's date helper.
PROBE = """
<script>
const bar = document.querySelector('[data-index="2"] .bar');
const toggle = document.querySelector('.toggle');
toggle.focus();
const openCount = document.querySelectorAll('.row.task').length;
toggle.click();
const collapsedToggle = document.activeElement;
const collapsedCount = document.querySelectorAll('.row.task').length;
collapsedToggle.click();
const readout = document.createElement("pre");
readout.id = "audit";
readout.textContent = JSON.stringify({
  zone: Intl.DateTimeFormat().resolvedOptions().timeZone,
  diamonds: [...document.querySelectorAll(".diamond")].map(n => parseFloat(n.style.left)),
  shade: [...document.querySelectorAll("#layer .day")].map(n => parseFloat(n.style.left)),
  bar: parseFloat(bar.style.left),
  end: parseFloat(bar.style.left) + parseFloat(bar.style.width),
  link: [...document.querySelectorAll("svg path")].at(-1).getAttribute("d"),
  toggles: [openCount, collapsedCount, document.querySelectorAll('.row.task').length],
  keyboardFocus: [collapsedToggle.getAttribute('aria-expanded'), document.activeElement.getAttribute('aria-expanded')],
});
document.body.append(readout);
</script>
"""


def export(folder, start):
    source = json.loads((ROOT / "examples/parallel-tracks.jplan").read_bytes())
    plan = source["plan"]
    plan["start"] = start.isoformat()
    plan["calendar"]["holidays"] = {(start + dt.timedelta(days=4)).isoformat(): "Holiday"}
    plan["task_rules"] = {"2": {"milestone": True}}
    calendar = {"week": [None] * 4 + [[], None, None], "exceptions": []}
    for days in (2, 4):  # Open Saturday and override Monday's holiday.
        day = (start + dt.timedelta(days=days)).isoformat()
        calendar["exceptions"].append({
            "name": "Open", "from": day, "through": day,
            "shifts": [{"start": 480, "finish": 960}],
        })
    plan["resources"] = {"project_calendar": "Site", "calendars": {"Site": calendar}}
    project = folder / "example.jplan"
    project.write_text(json.dumps(source))
    page = folder / "example.html"
    subprocess.run([CLI, "html", project, page], check=True)
    html = page.read_text(encoding="utf-8")
    page.write_text(html.replace("</body>", PROBE + "</body>"), encoding="utf-8")
    return page


def export_typed_links(folder, kind):
    source = json.loads((ROOT / "examples/parallel-tracks.jplan").read_bytes())
    task = source["plan"]["tasks"][2]
    source["plan"]["task_rules"] = {str(task["id"]): {"links": {
        "2": {"kind": kind, "lag": 120},
    }}}
    project = folder / "typed-links.jplan"
    project.write_text(json.dumps(source))
    page = folder / "typed-links.html"
    subprocess.run([CLI, "html", project, page], check=True)
    probe = """
<script>
const target = document.querySelector('[data-index="2"] .bar');
const source = document.querySelector('[data-index="1"] .bar');
const path = document.querySelector('#links path');
const readout = document.createElement('pre');
readout.id = 'audit';
const extent = bar => {
  const start = parseFloat(bar.style.left);
  return [start, start + parseFloat(bar.style.width)];
};
readout.textContent = JSON.stringify([extent(source), extent(target), path.getAttribute('d')]);
document.body.append(readout);
</script>
"""
    page.write_text(page.read_text(encoding="utf-8").replace("</body>", probe + "</body>"), encoding="utf-8")
    return page


@unittest.skipUnless(CHROME, "Set CHROME to a Chromium executable")
class Viewer(unittest.TestCase):
    def setUp(self):
        self.browser = None
        if os.name == "nt":
            # Windows Chrome inherits the system time zone even with TZ set.
            from playwright.sync_api import sync_playwright

            driver = self.enterContext(sync_playwright())
            self.browser = driver.chromium.launch(executable_path=CHROME)
            self.addCleanup(self.browser.close)

    def render(self, page, zone):
        if self.browser is not None:
            tab = self.browser.new_page(timezone_id=zone)
            try:
                tab.goto(page.as_uri())
                return tab.content()
            finally:
                tab.close()

        result = subprocess.run(
            [CHROME, "--headless", "--disable-background-networking",
             "--disable-component-update", "--no-first-run", "--no-default-browser-check",
             f"--user-data-dir={page.parent / 'profile'}", "--dump-dom", page.as_uri()],
            env=dict(os.environ, TZ=zone), capture_output=True, encoding="utf-8", timeout=30,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        return result.stdout

    def test_wall_clock_geometry_across_both_clock_changes(self):
        for start in (dt.date(2026, 3, 5), dt.date(2026, 10, 29)):
            for zone in ("UTC", "Australia/Brisbane", "America/New_York"):
                with self.subTest(start=start, zone=zone), tempfile.TemporaryDirectory() as temp:
                    folder = Path(temp)
                    page = export(folder, start)
                    match = re.search(r'<pre id="audit">([^<]+)</pre>', self.render(page, zone))
                    self.assertIsNotNone(match, "The offline viewer did not finish rendering")
                    data = json.loads(match[1])
                    self.assertEqual(data["zone"], zone)
                    self.assertEqual(data["shade"], [34 * n for n in (3, 5, 10, 11)])
                    self.assertEqual(len(data["diamonds"]), 2)
                    self.assertAlmostEqual(data["diamonds"][0], (2 + 17 / 24) * 34, delta=0.01)
                    finish = (7 + 17 / 24) * 34
                    self.assertAlmostEqual(data["diamonds"][1], finish, delta=0.01)
                    self.assertAlmostEqual(data["bar"], (4 + 8 / 24) * 34, delta=0.01)
                    self.assertAlmostEqual(data["end"], finish, delta=0.01)
                    tip = float(re.findall(r"H([\d.]+)", data["link"])[-1])
                    self.assertAlmostEqual(tip, finish - 1, delta=0.01)
                    self.assertEqual(data["toggles"], [7, 5, 7])
                    self.assertEqual(data["keyboardFocus"], ["false", "true"])

    def test_links_connect_the_declared_bar_edges(self):
        for kind in ("finish_start", "start_start", "finish_finish", "start_finish"):
            with self.subTest(kind=kind), tempfile.TemporaryDirectory() as temp:
                page = export_typed_links(Path(temp), kind)
                match = re.search(r'<pre id="audit">([^<]+)</pre>', self.render(page, "UTC"))
                self.assertIsNotNone(match, "The offline viewer did not finish rendering")
                source, target, path = json.loads(match[1])
                from_finish = kind.startswith("finish")
                to_finish = kind.endswith("finish")
                self.assertAlmostEqual(float(re.match(r"M([\d.]+)", path)[1]), source[from_finish], delta=0.01)
                tip = float(re.findall(r"H([\d.]+)", path)[-1])
                self.assertAlmostEqual(tip, target[to_finish] + (1 if to_finish else -1), delta=0.01)


if __name__ == "__main__":
    unittest.main()
