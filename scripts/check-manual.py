"""Verify the generated manual and its linked local assets."""
import argparse
import ast
import json
import re
import tomllib
from html.parser import HTMLParser
from pathlib import Path, PurePosixPath
from urllib.parse import unquote, urljoin, urlsplit


class Page(HTMLParser):
    def __init__(self):
        super().__init__()
        self.anchors = set()
        self.references = []
        self.base = None

    def handle_starttag(self, tag, attrs):
        attributes = dict(attrs)
        if anchor := attributes.get("id"):
            self.anchors.add(anchor)
        if tag == "base":
            self.base = attributes.get("href")
            return
        for name in ("href", "src", "poster"):
            if reference := attributes.get(name):
                self.references.append(reference)
        if tag == "img" and "alt" not in attributes:
            raise ValueError("image has no alt attribute")


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("output", type=Path)
    cli.add_argument("--mount", default="/", help="site's deployment path, ending with /")
    args = cli.parse_args()
    mount = args.mount
    if not mount.startswith("/") or not mount.endswith("/") or mount.startswith("//"):
        cli.error("--mount must look like / or /repository/")
    root = args.output.resolve(strict=True)
    source = Path(__file__).resolve().parents[1]
    config = tomllib.loads((source / "book.toml").read_text(encoding="utf-8"))
    chapters = source / config["book"]["src"]
    summary = (chapters / "SUMMARY.md").read_text(encoding="utf-8")
    index = set(re.findall(r"\]\(([^()]+\.md)\)", summary))
    not_found = config["output"]["html"]["input-404"]
    expected = {
        path.relative_to(chapters).as_posix()
        for path in chapters.rglob("*.md")
        if path.relative_to(chapters).as_posix() not in {"SUMMARY.md", not_found}
    }
    if not index or index != expected:
        raise ValueError(f"SUMMARY.md and chapters differ: {sorted(index ^ expected)}")

    errors = []
    pages = {}
    for path in sorted(root.rglob("*.html")):
        page = Page()
        key = path.relative_to(root).as_posix()
        try:
            page.feed(path.read_text(encoding="utf-8"))
        except ValueError as error:
            errors.append(f"{key}: {error}")
        pages[key] = page

    expected_pages = {str(PurePosixPath(chapter).with_suffix(".html")) for chapter in expected}
    for name in sorted((expected_pages | {"404.html", "print.html", "toc.html"}) - pages.keys()):
        errors.append(f"missing page {name}")
    if pages.get("404.html") and pages["404.html"].base != mount:
        errors.append(f"404 base is {pages['404.html'].base!r}, expected {mount!r}")

    origin = "https://manual.invalid"

    def check_reference(from_file, raw, base=None):
        absolute = urlsplit(urljoin(origin + mount + from_file, base or ""))
        target = urlsplit(urljoin(absolute.geturl(), raw))
        if target.scheme in {"mailto", "data", "tel"}:
            return
        if target.scheme == "https" and target.netloc != "manual.invalid":
            return
        url_path = unquote(target.path)
        if target.netloc != "manual.invalid" or not url_path.startswith(mount):
            errors.append(f"{from_file}: link escapes the manual at {raw}")
            return
        name = url_path.removeprefix(mount)
        if not name or name.endswith("/"):
            name += "index.html"
        file = root / name
        if not file.is_relative_to(root) or ".." in PurePosixPath(name).parts or not file.is_file():
            errors.append(f"{from_file}: missing target {raw}")
        elif target.fragment and name in pages:
            fragment = unquote(target.fragment)
            if fragment not in pages[name].anchors:
                errors.append(f"{from_file}: missing anchor {raw}")

    for name, page in pages.items():
        for raw in page.references:
            check_reference(name, raw, page.base)

    for path in root.rglob("*.css"):
        text = path.read_text(encoding="utf-8")
        for raw in re.findall(r"""url\(\s*['"]?([^'")\s]+)""", text):
            check_reference(path.relative_to(root).as_posix(), raw)

    search_files = list(root.glob("searchindex-*.js"))
    if len(search_files) != 1:
        errors.append("expected one search index")
    else:
        index_script = search_files[0].read_text(encoding="utf-8")
        match = re.search(r"""JSON\.parse\(('(?:\\.|[^'\\])*')\)""", index_script)
        if not match:
            errors.append("could not read the mdBook search index")
        else:
            # mdBook writes the JSON document as a single-quoted JavaScript string.
            document = json.loads(ast.literal_eval(match[1]))
            search_targets = document["doc_urls"]
            indexed = set()
            for raw in search_targets:
                indexed.add(urlsplit(raw).path)
                check_reference("index.html", raw)
            for name in sorted(expected_pages - indexed):
                errors.append(f"chapter absent from search: {name}")

    for name in ("parallel-tracks.jplan", "parallel-tracks.xml", "orchard-pilot.jplan"):
        sample = root / "samples" / name
        if not sample.is_file() or sample.read_bytes() != (source / "examples" / name).read_bytes():
            errors.append(f"download differs from source: {name}")

    for name in ("LICENSE-MIT", "LICENSE-APACHE"):
        licence = root / "licenses" / f"{name}.txt"
        if not licence.is_file() or licence.read_bytes() != (source / name).read_bytes():
            errors.append(f"licence download differs from source: {name}")

    for font, notice in (("OPEN-SANS", "licenses/LICENSE-APACHE.txt"),
                         ("SOURCE-CODE-PRO", "third-party/SOURCE-CODE-PRO-LICENSE.txt")):
        bundled = root / "fonts" / f"{font}-LICENSE.txt"
        if not bundled.is_file() or bundled.read_bytes().split() != (chapters / notice).read_bytes().split():
            errors.append(f"manual font notice differs from mdBook: {font}")

    if errors:
        raise SystemExit("\n".join(errors))
    print(f"Verified {len(expected_pages)} chapters, {len(pages)} HTML pages, local links, "
          f"anchors, styles, search, and sample and licence downloads at {mount}")


if __name__ == "__main__":
    main()
