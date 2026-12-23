"""Writes the licences of the Rust packages in Rustify. Usage: notices.py <target triple> <output file>"""
import json
import subprocess
import sys
from pathlib import Path

target, output = sys.argv[1:]
command = ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", target]
root = Path(__file__).parent.parent
packages = json.loads(subprocess.run(command, cwd=root / "app", check=True, capture_output=True).stdout)["packages"]
texts = {}
for package in sorted(packages, key=lambda p: (p["name"], p["version"])):
    if package["source"] is None:
        continue
    title = f"{package['name']} {package['version']} ({package['license'] or 'see the text below'})"
    folder = Path(package["manifest_path"]).parent
    files = [f for f in sorted(folder.iterdir()) if f.is_file() and f.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "COPYRIGHT", "UNLICENSE"))]
    text = "\n\n".join(f.read_text("utf-8", "replace").strip() for f in files)
    texts.setdefault(text or f"No licence file in the package. Source: {package['repository']}", []).append(title)
rule = "\n\n" + "=" * 80 + "\n\n"
body = rule.join("\n".join(titles) + "\n\n" + text for text, titles in texts.items())
Path(output).parent.mkdir(parents=True, exist_ok=True)
Path(output).write_text("Rustify contains these packages.\n" + rule + body + "\n", "utf-8")
print(f"{len(packages) - 1} packages, {len(texts)} licence texts")
