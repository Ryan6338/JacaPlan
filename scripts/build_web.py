"""Build the static JacaPlan web editor and an optional self-contained HTML copy."""

import argparse
import base64
import gzip
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[1]
TARGET = "wasm32-unknown-unknown"
OUTPUT = ROOT / "dist/web"


def data_url(mime, data):
    return f"data:{mime};base64," + base64.b64encode(data).decode("ascii")


def standalone(folder):
    """Inline local resources so opening the file does not require an HTTP server."""
    html = (folder / "index.html").read_text(encoding="utf-8")
    css = (folder / "app.css").read_text(encoding="utf-8")
    app = (folder / "app.js").read_text(encoding="utf-8")
    bindings = (folder / "jacaplan.js").read_text(encoding="utf-8")
    files = data_url("text/javascript", (folder / "files.js").read_bytes())
    # Only rewrite ES module imports. WebAssembly also uses "./files.js"
    # as a literal key in the import object.
    bindings = "".join(line.replace("./files.js", files) if line.startswith("import ") else line
                       for line in bindings.splitlines(keepends=True))
    app = app.replace("./jacaplan.js", data_url("text/javascript", bindings.encode()))
    app = app.replace("./editor.bin", data_url("application/octet-stream", (folder / "editor.bin").read_bytes()))
    html = html.replace("./jacaplan.png", data_url("image/png", (folder / "jacaplan.png").read_bytes()))
    html = html.replace('<link rel="stylesheet" href="./app.css">', f"<style>{css}</style>")
    html = html.replace('<script type="module" src="./app.js"></script>', f'<script type="module">{app}</script>')
    path = ROOT / "dist/JacaPlan.html"
    path.write_text(html, encoding="utf-8")
    print(f"Standalone editor in {path}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--standalone", action="store_true", help="Also build dist/JacaPlan.html")
    args = parser.parse_args()
    tool = os.environ.get("WASM_BINDGEN", "wasm-bindgen")
    packages = tomllib.loads((ROOT / "Cargo.lock").read_text(encoding="utf-8"))["package"]
    version = next(package["version"] for package in packages if package["name"] == "wasm-bindgen")
    if not shutil.which(tool) or subprocess.check_output([tool, "--version"], text=True).strip() != f"wasm-bindgen {version}":
        raise SystemExit(f"Install the matching CLI with cargo install wasm-bindgen-cli --locked --version {version}")

    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--format-version", "1", "--locked", "--no-deps"], cwd=ROOT
    ))
    subprocess.run(["cargo", "build", "--target", TARGET, "--profile", "web",
                    "--bin", "jacaplan", "--locked"], check=True, cwd=ROOT)
    wasm = Path(metadata["target_directory"]) / TARGET / "web/jacaplan.wasm"
    with tempfile.TemporaryDirectory(dir=wasm.parent) as temp:
        folder = Path(temp)
        subprocess.run([tool, "--target", "web", "--no-typescript", "--remove-name-section",
                        "--out-dir", folder, wasm], check=True)
        # Keep each static asset below the 25 MiB Cloudflare Pages limit.
        # A .bin extension avoids implicit gzip decoding on some static hosts.
        binary = (folder / "jacaplan_bg.wasm").read_bytes()
        compressed = gzip.compress(binary, compresslevel=9, mtime=0)
        if len(compressed) > 25 * 1024 * 1024:
            raise SystemExit("The compressed editor exceeds the Pages single-file limit.")
        OUTPUT.mkdir(parents=True, exist_ok=True)
        (OUTPUT / "editor.bin").write_bytes(compressed)
        shutil.copyfile(folder / "jacaplan.js", OUTPUT / "jacaplan.js")
        shutil.copyfile(ROOT / "assets/jacaplan.png", OUTPUT / "jacaplan.png")
        for name in ("index.html", "app.js", "app.css", "files.js", "_headers"):
            shutil.copyfile(ROOT / "web" / name, OUTPUT / name)
    print(f"Web editor in {OUTPUT} ({len(compressed) / 2**20:.1f} MiB compressed)")
    if args.standalone:
        standalone(OUTPUT)


if __name__ == "__main__":
    main()
