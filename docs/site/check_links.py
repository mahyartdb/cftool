#!/usr/bin/env python3
"""Check every relative link and image in the Markdown docs and the site.

Usage: python docs/site/check_links.py

Exits non-zero and prints each broken reference. External URLs are not
fetched; only references that resolve inside the repository are checked.
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

import build

ROOT = Path(__file__).resolve().parent.parent.parent
# The directory build.py writes to: the same one the Pages workflow uploads.
SITE = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else ROOT / "_site"
DOCS = ROOT / "docs"
MD_FILES = sorted(p for p in DOCS.rglob("*.md") if SITE not in p.parents) + [
    ROOT / "README.md",
    ROOT / "CHANGELOG.md",
]
HTML_FILES = sorted(SITE.rglob("*.html"))

LINK = re.compile(r"(?<!!)\[[^\]]*\]\(([^)\s]+)\)")
IMAGE = re.compile(r"!\[[^\]]*\]\(([^)\s]+)\)")
HTML_REF = re.compile(r'(?:href|src)="([^"]+)"')
EXTERNAL = re.compile(r"^[a-z][a-z0-9+.-]*:")


def headings(path: Path) -> set[str]:
    ids: set[str] = set()
    in_code = False
    for line in path.read_text(encoding="utf-8").split("\n"):
        if line.strip().startswith("```"):
            in_code = not in_code
            continue
        if in_code:
            continue
        match = build.HEADING.match(line.strip())
        if match:
            ids.add(build.slug(match.group(2)))
    return ids


def site_path(md: Path) -> Path:
    """Where a Markdown file lands once the site is built."""
    if DOCS in md.parents and md.parent == DOCS and md.stem in {
        name for name, _, _ in build.GUIDES
    }:
        return SITE / "docs" / md.stem / "index.html"
    return md


def locate(src: Path, target: str) -> Path | None:
    """Resolve a relative reference against where `src` lives on the site.

    A link in a guide (`docs/foo.md`) is written relative to `docs/`, but the
    page is served from `docs/site/docs/foo/`, so sibling guides are found one
    level up from the source and then mapped to their built location.
    """
    clean = target.split("#", 1)[0]
    if not clean:
        return src
    bases = [src.parent]
    for base in bases:
        # In a Markdown source a trailing slash names a directory, which
        # GitHub renders; on the site it must be a built index page.
        if clean.endswith("/") and src.suffix == ".md":
            path = (base / clean).resolve()
            if path.is_dir():
                return path
        name = clean + "index.html" if clean.endswith("/") else clean
        path = (base / name).resolve()
        if path.exists():
            return path
    # `warp.md` written in a guide means the built `warp/index.html`.
    if src.suffix == ".md" and clean.endswith(".md"):
        built = SITE / "docs" / clean[: -len(".md")] / "index.html"
        if built.exists():
            return built
    return None


def check_md(path: Path) -> list[str]:
    problems = []
    text = path.read_text(encoding="utf-8")
    ids = headings(path)
    in_code = False
    for number, line in enumerate(text.split("\n"), 1):
        if line.strip().startswith("```"):
            in_code = not in_code
            continue
        if in_code:
            continue
        for target in IMAGE.findall(line) + LINK.findall(line):
            if EXTERNAL.match(target) or target.startswith("//"):
                continue
            anchor = target.split("#", 1)[1] if "#" in target else ""
            dest = locate(path, target)
            if dest is None:
                problems.append(f"{path.relative_to(ROOT)}:{number}: missing {target}")
                continue
            if anchor and dest.suffix == ".md":
                if anchor not in headings(dest) and anchor not in ids:
                    problems.append(
                        f"{path.relative_to(ROOT)}:{number}: no heading '{anchor}' in {dest.relative_to(ROOT)}"
                    )
    return problems


def check_html(path: Path) -> list[str]:
    problems = []
    text = path.read_text(encoding="utf-8")
    for target in HTML_REF.findall(text):
        if EXTERNAL.match(target) or target.startswith("//"):
            continue
        if target.startswith("#"):
            if f'id="{target[1:]}"' not in text:
                problems.append(f"{path.relative_to(SITE)}: no id {target}")
            continue
        anchor = target.split("#", 1)[1] if "#" in target else ""
        clean = target.split("#", 1)[0]
        if clean.endswith("/"):
            clean += "index.html"
        dest = (path.parent / clean).resolve()
        if not dest.exists():
            problems.append(f"{path.relative_to(SITE)}: missing {target}")
            continue
        if anchor and dest.suffix == ".html":
            if f'id="{anchor}"' not in dest.read_text(encoding="utf-8"):
                problems.append(
                    f"{path.relative_to(SITE)}: no id '{anchor}' in {dest.relative_to(SITE)}"
                )
    return problems


def main() -> int:
    problems: list[str] = []
    for path in MD_FILES:
        problems += check_md(path)
    for path in HTML_FILES:
        problems += check_html(path)
    if problems:
        print(f"{len(problems)} broken reference(s):")
        for problem in problems:
            print(f"  {problem}")
        return 1
    print(
        f"OK: {len(MD_FILES)} Markdown files and {len(HTML_FILES)} HTML files, "
        "no broken references"
    )
    return 0


if __name__ == "__main__":
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    sys.exit(main())
