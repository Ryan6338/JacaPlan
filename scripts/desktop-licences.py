"""Collect the licence texts for the portable planner, across all release targets."""

import argparse
import json
from pathlib import Path
import re
import subprocess
import xml.etree.ElementTree as ET

ROOT = Path(__file__).resolve().parents[1]
OUTPUT = ROOT / "licenses/desktop.json"
SUPPLEMENTS = ROOT / "licenses/third-party"
TARGETS = (
    "x86_64-pc-windows-msvc",
    "x86_64-unknown-linux-gnu",
    "aarch64-unknown-linux-gnu",
    "x86_64-apple-darwin",
    "aarch64-apple-darwin",
    "wasm32-unknown-unknown",
)


def cargo(*args):
    return subprocess.check_output(["cargo", *args, "--locked"], cwd=ROOT, encoding="utf-8")


def packages():
    metadata = json.loads(cargo("metadata", "--format-version=1"))
    # Exclude test tools, build scripts and procedural macros. A single union
    # lets the same checked-in inventory serve the desktop and web builds.
    tree = cargo("tree", "-p", "jacaplan", "--edges=normal,no-proc-macro", "--prefix=none",
                 "--color=never", *(f"--target={target}" for target in TARGETS))
    linked = set(re.findall(r"^(\S+) v(\S+)", tree, re.M))
    result = {}
    for package in metadata["packages"]:
        key = package["name"], package["version"]
        if key not in linked:
            continue
        linked.remove(key)
        if package["id"] not in metadata["workspace_members"]:
            result[key] = package
    if linked or not result:
        raise ValueError(f"Could not resolve the planner dependency list: {linked}")
    return result


def text(path):
    return path.read_text(encoding="utf-8-sig").strip()


def supplements(package, all_packages):
    # Some workspaces publish individual crates without the repository licences.
    # Sources for the stored copies are listed in ATTRIBUTION.md.
    repo = package["repository"] or ""
    name = package["name"]
    apache = ROOT / "LICENSE-APACHE"
    if repo.startswith("https://github.com/emilk/egui"):
        return [SUPPLEMENTS / "egui-MIT.txt", apache]
    if repo == "https://github.com/AccessKit/accesskit":
        if package["license"] == "Apache-2.0":
            return [apache]
        return [SUPPLEMENTS / "accesskit-MIT.txt", apache]
    if repo == "https://github.com/madsmtm/objc2":
        files = [SUPPLEMENTS / "objc2-MIT.txt"]
        if "LICENSE.md" in text(Path(package["manifest_path"]).with_name("README.md")):
            files.append(SUPPLEMENTS / "objc2-LICENSE.md")
        return files
    if name == "dispatch":
        # Steven Sheldon's MIT text from the same author's Objective-C bindings.
        return [SUPPLEMENTS / "objc2-MIT.txt"]
    if name == "clipboard-win":
        return [SUPPLEMENTS / "clipboard-win-BSL.txt"]
    if name == "profiling":
        return [SUPPLEMENTS / "profiling-MIT.txt", apache]
    if name == "atspi-proxies":
        sibling = next(p for p in all_packages.values() if p["name"] == "atspi")
        return [Path(sibling["manifest_path"]).with_name("LICENSE-MIT.txt"), apache]
    raise ValueError(f"Review the missing licence for {name} {package['version']}")


def notices(package, all_packages):
    directory = Path(package["manifest_path"]).parent
    # Path ordering differs between Windows and Unix. Sort by the portable name.
    prefixes = ("licen", "copying", "copyright", "notice", "unlicense")
    files = sorted(
        (p for p in directory.iterdir() if p.is_file() and p.name.lower().startswith(prefixes)),
        key=lambda path: path.name,
    )
    if not files:
        files = supplements(package, all_packages)
    for path in files:
        yield path.name, text(path)
    name = package["name"]
    if name == "ring":
        for extra in ("src/polyfill/once_cell/LICENSE-APACHE",
                      "src/polyfill/once_cell/LICENSE-MIT", "third_party/fiat/LICENSE"):
            yield extra, text(directory / extra)
    if name == "tracing-core":
        yield "src/spin/LICENSE", text(directory / "src/spin/LICENSE")
    if name == "webpki-roots":
        yield "Trust data", "Root certificates from the Mozilla Root Store."
    if name == "epaint_default_fonts":
        yield "Font notices", "See Fonts in About JacaPlan for the bundled font licences."
    if name.startswith("wayland-"):
        if name == "wayland-protocols":
            yield "protocols/COPYING", text(directory / "protocols/COPYING")
        for xml in sorted(directory.rglob("*.xml"), key=Path.as_posix):
            notice = ET.parse(xml).findtext("copyright")
            if notice:
                yield xml.relative_to(directory).as_posix(), notice.strip()
        licences = directory / "plasma-wayland-protocols/LICENSES"
        for path in sorted(licences.glob("*.txt"), key=Path.as_posix):
            yield path.relative_to(directory).as_posix(), text(path)


def generate():
    crates = packages()
    entries = []
    # Store identical texts once, including the many copies of Apache 2.0.
    texts = {}
    for (name, version), package in sorted(crates.items()):
        files = []
        for filename, notice in notices(package, crates):
            if not notice:
                raise ValueError(f"Empty notice in {name}: {filename}")
            files.append((filename, texts.setdefault(notice, len(texts))))
        entries.append({"name": f"{name} {version}", "license": package["license"], "files": files})
    print(f"{len(entries)} planner dependencies, {len(texts)} distinct notices")
    return json.dumps({"packages": entries, "texts": list(texts)}, indent=2, ensure_ascii=False) + "\n"


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="fail if the inventory needs updating")
    args = parser.parse_args()
    content = generate()
    if args.check:
        if not OUTPUT.exists() or OUTPUT.read_text(encoding="utf-8") != content:
            raise SystemExit("Run python scripts/desktop-licences.py and review licenses/desktop.json")
    else:
        OUTPUT.write_text(content, encoding="utf-8", newline="\n")
