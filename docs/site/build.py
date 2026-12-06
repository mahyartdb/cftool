#!/usr/bin/env python3
"""Render the user guides in docs/*.md into docs/site/docs/<name>/index.html.

Standard library only: the runner has Python 3.12 and no Markdown package,
and the guides use a deliberately small subset of Markdown.
"""

from __future__ import annotations

import html
import re
import shutil
import sys
from pathlib import Path

SITE = Path(__file__).resolve().parent

# Guide id -> (title, blurb). Order is the sidebar order.
GUIDES = [
    ("getting-started", "Getting started", "Install and run your first scan"),
    ("cli", "CLI reference", "Commands, output and exit codes"),
    ("warp", "WARP scanner", "Handshakes, ports and validation"),
    ("cdn", "CDN scanner", "Edge latency and the download test"),
    ("gui", "Desktop app", "The cftool-gui window"),
    ("configuration", "Configuration", "The config file and identity.json"),
    ("faq", "FAQ", "Questions and known limitations"),
    ("contributing", "Contributing", "Build, test, open a pull request"),
]

INLINE_CODE = re.compile(r"(`+)(.+?)\1")
LINK = re.compile(r"(?<!!)\[([^\]]+)\]\(([^)\s]+)\)")
IMAGE_PATTERN = re.compile(r"!\[([^\]]*)\]\(([^)\s]+)\)")
BOLD = re.compile(r"\*\*(.+?)\*\*")
ITALIC = re.compile(r"(?<!\*)\*([^*\s][^*]*?[^*\s]|[^*\s])\*(?!\*)")
HEADING = re.compile(r"^(#{1,4})\s+(.*)$")
ITEM = re.compile(r"^(\s*)([-*]|\d+\.)\s+(.*)$")
SEPARATOR = re.compile(r"^[-: ]+$")


def slug(text: str) -> str:
    text = re.sub(r"[`*_]", "", text).lower()
    return re.sub(r"[^a-z0-9 -]", "", text).replace(" ", "-")


def inline(text: str) -> str:
    """Escape, then apply the inline rules. Code spans are protected first."""
    spans: list[str] = []

    def keep(match: re.Match[str]) -> str:
        spans.append(f"<code>{html.escape(match.group(2))}</code>")
        return f"\x00{len(spans) - 1}\x00"

    def image(match: re.Match[str]) -> str:
        # An image under the site root (`site/img/x.png`), written relative to
        # docs/, is two levels up from the page the guide is served from.
        src = re.sub(r"^site/", "../../", match.group(2))
        return f'<img src="{html.escape(src)}" alt="{html.escape(match.group(1))}">'

    def link(match: re.Match[str]) -> str:
        # A guide links its siblings as name.md; on the site each is a
        # directory with an index, so name.md -> ../name/.
        href = re.sub(r"^(?!https?://)([^#:/]+)\.md\b", r"../\1/", match.group(2))
        return f'<a href="{html.escape(href)}">{match.group(1)}</a>'

    text = INLINE_CODE.sub(keep, text)
    text = html.escape(text)
    text = IMAGE_PATTERN.sub(image, text)
    text = LINK.sub(link, text)
    text = BOLD.sub(r"<strong>\1</strong>", text)
    text = ITALIC.sub(r"<em>\1</em>", text)
    return re.sub(r"\x00(\d+)\x00", lambda m: spans[int(m.group(1))], text)


def table(cells: list[list[str]], out: list[str]) -> None:
    header, align, body = cells[0], cells[1], cells[2:]

    def klass(spec: str) -> str:
        if spec.startswith(":") and spec.endswith(":"):
            return ' class="center"'
        if spec.endswith(":"):
            return ' class="right"'
        return ""

    def row(values: list[str], tag: str) -> None:
        out.append("<tr>")
        for value, spec in zip(values, align + [""] * len(values)):
            out.append(f"<{tag}{klass(spec)}>{inline(value)}</{tag}>")
        out.append("</tr>")

    out.append("<table><thead>")
    row(header, "th")
    out.append("</thead><tbody>")
    for values in body:
        row(values, "td")
    out.append("</tbody></table>")


def render(md: str) -> str:
    out: list[str] = []
    lines = md.split("\n")
    i = 0
    list_kind: str | None = None
    paragraph: list[str] = []

    def flush() -> None:
        if paragraph:
            out.append(f"<p>{inline(' '.join(paragraph))}</p>")
            paragraph.clear()

    def close_list() -> None:
        nonlocal list_kind
        if list_kind:
            out.append(f"</{list_kind}>")
            list_kind = None

    while i < len(lines):
        line = lines[i]
        stripped = line.strip()

        if stripped.startswith("```"):
            flush()
            close_list()
            lang = stripped[3:].strip()
            body = []
            i += 1
            while i < len(lines) and not lines[i].strip().startswith("```"):
                body.append(lines[i])
                i += 1
            out.append("<pre><code>")
            for raw in body:
                if lang == "console" and raw.startswith("$ "):
                    out.append(
                        f'<span class="t-prompt">$</span> {html.escape(raw[2:])}'
                    )
                else:
                    out.append(html.escape(raw))
            out.append("</code></pre>")
            i += 1
            continue

        if not stripped:
            flush()
            close_list()
            i += 1
            continue

        if stripped in ("---", "***"):
            flush()
            close_list()
            out.append("<hr>")
            i += 1
            continue

        heading = HEADING.match(stripped)
        if heading:
            flush()
            close_list()
            level, text = len(heading.group(1)), heading.group(2)
            out.append(f'<h{level} id="{slug(text)}">{inline(text)}</h{level}>')
            i += 1
            continue

        if stripped.startswith("> "):
            flush()
            close_list()
            quote = []
            while i < len(lines) and lines[i].strip().startswith(">"):
                quote.append(lines[i].strip()[1:].strip())
                i += 1
            out.append(f"<blockquote>{inline(' '.join(quote))}</blockquote>")
            continue

        if stripped.startswith("|"):
            flush()
            close_list()
            cells = []
            while i < len(lines) and lines[i].strip().startswith("|"):
                cells.append([c.strip() for c in lines[i].strip().strip("|").split("|")])
                i += 1
            if len(cells) > 1 and SEPARATOR.match("".join(cells[1])):
                table(cells, out)
            else:
                raise SystemExit(f"table without a separator row: {cells[0]}")
            continue

        item = ITEM.match(line)
        if item:
            flush()
            kind = "ul" if item.group(2) in "-*" else "ol"
            if list_kind != kind:
                close_list()
                list_kind = kind
                out.append(f"<{kind}>")
            out.append(f"<li>{inline(item.group(3))}</li>")
            i += 1
            continue

        paragraph.append(stripped)
        i += 1

    flush()
    close_list()
    return "\n".join(out)


PAGE = """<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>{title} — cftool</title>
  <meta name="description" content="{blurb}">
  <meta name="color-scheme" content="light dark">
  <link rel="icon" href="../../favicon.svg" type="image/svg+xml">
  <link rel="stylesheet" href="../../style.css">
</head>
<body>
  <header class="site-header">
    <nav class="wrap nav" aria-label="Main">
      <a class="brand" href="../../"><img src="../../favicon.svg" alt="" width="22" height="22"> cftool</a>
      <ul class="nav-links">
        <li><a href="../getting-started/">Get started</a></li>
        <li><a href="../cli/">CLI reference</a></li>
        <li><a href="../warp/">WARP scanner</a></li>
        <li><a href="../cdn/">CDN scanner</a></li>
        <li><a href="https://github.com/mahyartdb/cftool" class="nav-github">GitHub<span class="arrow" aria-hidden="true">↗</span></a></li>
      </ul>
    </nav>
  </header>
  <div class="wrap doc-layout">
    <nav class="doc-side" aria-label="Documentation">
      <h2>Documentation</h2>
      <ul>
{nav}
      </ul>
    </nav>
    <main class="doc-main">
{body}
      <nav class="pager" aria-label="Pages">
{pager}
      </nav>
    </main>
  </div>
  <footer class="site-footer">
    <p class="wrap foot-legal">Released under the <a href="https://github.com/mahyartdb/cftool/blob/main/LICENSE">MIT License</a>. cftool is not affiliated with Cloudflare. Cloudflare and WARP are trademarks of Cloudflare, Inc.</p>
  </footer>
</body>
</html>
"""


def main(out_dir: Path) -> None:
    docs = SITE.parent
    for index, (name, title, blurb) in enumerate(GUIDES):
        md = (docs / f"{name}.md").read_text(encoding="utf-8")
        nav = "\n".join(
            f'        <li><a href="../{other}/"'
            + (' aria-current="page"' if other == name else "")
            + f">{label}</a></li>"
            for other, label, _ in GUIDES
        )
        pager = []
        if index > 0:
            prev_name, prev_title, _ = GUIDES[index - 1]
            pager.append(
                f'        <a class="pager-prev" href="../{prev_name}/" rel="prev">'
                f"<strong>← {prev_title}</strong></a>"
            )
        if index < len(GUIDES) - 1:
            next_name, next_title, _ = GUIDES[index + 1]
            pager.append(
                f'        <a class="pager-next" href="../{next_name}/" rel="next">'
                f"<strong>{next_title} →</strong></a>"
            )
        page = PAGE.format(
            title=html.escape(title),
            blurb=html.escape(blurb),
            nav=nav,
            body=render(md),
            pager="\n".join(pager),
        )
        target = out_dir / "docs" / name
        target.mkdir(parents=True, exist_ok=True)
        (target / "index.html").write_text(page, encoding="utf-8", newline="\n")
        print(f"docs/{name}/index.html")

    # Static assets and the hand-written landing page, so the output
    # directory is the whole site and nothing else from docs/site can leak
    # into a published artifact.
    for asset in ("favicon.svg", "style.css"):
        shutil.copyfile(SITE / asset, out_dir / asset)
    shutil.copytree(SITE / "img", out_dir / "img", dirs_exist_ok=True)
    index = (SITE / "index.html").read_text(encoding="utf-8")
    (out_dir / "index.html").write_text(index, encoding="utf-8", newline="\n")
    print("index.html, style.css, favicon.svg, img/")


if __name__ == "__main__":
    main(Path(sys.argv[1]) if len(sys.argv) > 1 else SITE)
