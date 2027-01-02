"""Writes the licence notices of the libraries built into the app.

Both installers ship the result in their "licenses" folder. It is made while
packaging, from Cargo.lock, so that it always matches what was built:

    python third-party.py --target x86_64-pc-windows-msvc --out notices.txt

It stops if a library comes with a licence that is not on the list below, so
that nothing new goes out without someone looking at it.
"""

import argparse
import json
import re
import subprocess
import sys
from pathlib import Path

ALLOWED = {
    "0BSD",
    "Apache-2.0",
    "BlueOak-1.0.0",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "BSL-1.0",
    "CC0-1.0",
    "IJG",
    "ISC",
    "MIT",
    "MIT-0",
    "OFL-1.1",
    "Ubuntu-font-1.0",
    "Unicode-3.0",
    "Unlicense",
    "Zlib",
}
# Files that hold a licence or a notice, also in the C libraries inside a crate.
NOTICE = re.compile(r"^(LICEN[SC]E|COPYING|COPYRIGHT|NOTICE|PATENTS|UNLICENSE)", re.I)
NOT_TEXT = {".rs", ".toml", ".json", ".py", ".sh"}

MIT = """Permission is hereby granted, free of charge, to any person obtaining a copy of
this software and associated documentation files (the "Software"), to deal in
the Software without restriction, including without limitation the rights to
use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software is furnished to do so,
subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS
FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER
IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN
CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE."""

BSD3 = """Redistribution and use in source and binary forms, with or without modification,
are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.
2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.
3. Neither the name of the copyright holder nor the names of its contributors
   may be used to endorse or promote products derived from this software without
   specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND
ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR
ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
(INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON
ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE."""


def allowed(expression):
    """Whether every part of a licence expression offers a licence on the list."""
    # "A OR B" lets the app choose; "A AND B" needs both. No crate nests them
    # deeper than a bracketed choice inside an AND.
    parts = re.split(r"\s+AND\s+", expression)
    return all(
        any(choice.strip(" ()") in ALLOWED for choice in re.split(r"\s+OR\s+|/", part))
        for part in parts
    )


def shipped(target):
    """The packages that end up inside the app built for `target`."""
    metadata = json.loads(
        subprocess.check_output(
            ["cargo", "metadata", "--format-version", "1", "--locked",
             "--filter-platform", target]
        )
    )
    packages = {p["id"]: p for p in metadata["packages"]}
    nodes = {n["id"]: n for n in metadata["resolve"]["nodes"]}
    stack = [p["id"] for p in metadata["packages"] if p["name"] == "tandem-app"]
    seen = set()
    while stack:
        current = stack.pop()
        if current in seen:
            continue
        seen.add(current)
        for dep in nodes[current]["deps"]:
            # Normal dependencies only: build and test ones stay behind.
            if any(kind["kind"] is None for kind in dep["dep_kinds"]):
                stack.append(dep["pkg"])
    ours = set(metadata["workspace_members"])
    return {i: packages[i] for i in seen if i not in ours}


def notices(package):
    """The licence files that come with a package, as (name, text)."""
    folder = Path(package["manifest_path"]).parent
    found = []
    for path in sorted(folder.rglob("*")):
        relative = path.relative_to(folder)
        # Test data and developer scripts are not built into anything.
        if {"tests", "scripts", "target"} & set(relative.parts[:-1]):
            continue
        fonts = package["name"] == "epaint_default_fonts" and path.suffix == ".txt"
        wanted = fonts or (NOTICE.match(path.name) and path.suffix not in NOT_TEXT)
        if wanted and path.is_file():
            text = path.read_text(encoding="utf-8", errors="replace")
            text = text.replace("\r\n", "\n").strip()
            if text:
                found.append((relative.as_posix(), text))
    return found


def holders(package):
    names = [re.sub(r"\s*<[^>]*>", "", a) for a in package["authors"]]
    return ", ".join(names) or f"the {package['name']} authors"


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--target", action="append", required=True)
    parser.add_argument("--out", required=True)
    args = parser.parse_args()

    packages = {}
    for target in args.target:
        packages.update(shipped(target))
    packages = sorted(packages.values(), key=lambda p: (p["name"], p["version"]))

    refused = [
        f"{p['name']} {p['version']}: {p['license']}"
        for p in packages
        if not p["license"] or not allowed(p["license"])
    ]
    if refused:
        sys.exit(
            "Licences nobody has looked at (see third-party.py):\n  "
            + "\n  ".join(refused)
        )

    # The same text is printed once, under everything it covers.
    texts = {}
    without = []
    for package in packages:
        label = f"{package['name']} {package['version']}"
        found = notices(package)
        if not found:
            without.append(package)
        for name, text in found:
            texts.setdefault(text, []).append(f"{label} ({name})")

    lines = [
        "Libraries built into Kinwell Design",
        "",
        "Each is listed with its licence, followed by the licence texts and notices.",
        "Their source code is available from the address given.",
        "",
    ]
    for package in packages:
        lines.append(
            f"{package['name']} {package['version']}: {package['license']}"
            f"  {package['repository'] or 'https://crates.io/crates/' + package['name']}"
        )

    # Some packages carry no licence file: say which applies and give its text.
    if without:
        apache = next(
            (t for t in sorted(texts) if "Version 2.0, January 2004" in t
             and "TERMS AND CONDITIONS FOR USE" in t),
            None,
        )
        boost = next((t for t in sorted(texts) if "Boost Software License" in t), None)
        standard = {"Apache-2.0": apache, "BSL-1.0": boost}
        lines += ["", "=" * 78, "Libraries that carry no licence file of their own", ""]
        for package in without:
            label = f"{package['name']} {package['version']}"
            expression = package["license"]
            if "Apache-2.0" in expression and apache:
                lines.append(f"{label}: used under Apache-2.0, printed below.")
                texts[apache].append(label)
            elif "MIT" in expression:
                lines += ["", f"{label}", f"Copyright (c) {holders(package)}", "", MIT]
            elif "BSD-3-Clause" in expression:
                lines += ["", f"{label}", f"Copyright (c) {holders(package)}", "", BSD3]
            elif standard.get(expression):
                lines.append(f"{label}: used under {expression}, printed below.")
                texts[standard[expression]].append(label)
            else:
                sys.exit(f"No licence text for {label}: {expression}")

    for text, covers in sorted(texts.items(), key=lambda item: item[1][0]):
        lines += ["", "=" * 78, *covers, "-" * 78, text]

    Path(args.out).write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(f"{args.out}: {len(packages)} libraries, {len(texts)} licence texts")


if __name__ == "__main__":
    main()
