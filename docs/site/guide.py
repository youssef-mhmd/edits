"""Turns docs/user-guide.md into the website's guide page.

Handles the Markdown the guide uses: headings, paragraphs, lists (one level,
ordered or not), tables, bold, inline code and links. Standard library only.

    python guide.py docs/user-guide.md _site/guide.html
"""

import html
import re
import sys


def inline(text: str) -> str:
    out = html.escape(text, quote=False)
    out = re.sub(r"`([^`]+)`", r"<code>\1</code>", out)
    out = re.sub(r"\*\*([^*]+)\*\*", r"<strong>\1</strong>", out)
    out = re.sub(r"\[([^\]]+)\]\(([^)]+)\)", lambda m: f'<a href="{html.escape(m.group(2))}">{m.group(1)}</a>', out)
    return out


def slug(text: str) -> str:
    return re.sub(r"[^a-z0-9]+", "-", text.lower()).strip("-")


def convert(md: str) -> tuple[str, str, list[tuple[str, str]]]:
    body: list[str] = []
    toc: list[tuple[str, str]] = []
    title = "User guide"
    para: list[str] = []
    lst: list[str] = []
    lst_tag = "ul"
    table: list[list[str]] = []

    def flush():
        nonlocal para, lst, table
        if para:
            body.append(f"<p>{inline(' '.join(para))}</p>")
            para = []
        if lst:
            items = "".join(f"<li>{inline(i)}</li>" for i in lst)
            body.append(f"<{lst_tag}>{items}</{lst_tag}>")
            lst = []
        if table:
            head, rows = table[0], [r for r in table[2:]]
            th = "".join(f"<th>{inline(c)}</th>" for c in head)
            trs = "".join("<tr>" + "".join(f"<td>{inline(c)}</td>" for c in r) + "</tr>" for r in rows)
            body.append(f'<div class="table"><table><thead><tr>{th}</tr></thead><tbody>{trs}</tbody></table></div>')
            table = []

    for line in md.splitlines():
        s = line.strip()
        if not s:
            flush()
            continue
        if s.startswith("# "):
            flush()
            title = s[2:]
            continue
        if s.startswith("## "):
            flush()
            text = s[3:]
            toc.append((slug(text), text))
            body.append(f'<h2 id="{slug(text)}">{inline(text)}</h2>')
            continue
        if s.startswith("|"):
            if para or lst:
                flush()
            table.append([c.strip() for c in s.strip("|").split("|")])
            continue
        m = re.match(r"^(?:[-*]|(\d+)\.)\s+(.*)$", s)
        if m:
            if para or table:
                flush()
            lst_tag = "ol" if m.group(1) else "ul"
            lst.append(m.group(2))
            continue
        if lst and line.startswith("  "):
            lst[-1] += " " + s
            continue
        if lst or table:
            flush()
        para.append(s)
    flush()
    return title, "\n".join(body), toc


PAGE = """<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>edits user guide</title>
<meta name="description" content="How to use edits, the PDF reader and editor for Arabic and English.">
<link rel="icon" href="icon.svg" type="image/svg+xml">
<link rel="stylesheet" href="site.css">
</head>
<body>
<header class="top"><div class="wrap"><a href="./" class="brand"><img class="logo-light" src="lockup.svg" alt="edits" height="32"><img class="logo-dark" src="lockup-white.svg" alt="edits" height="32"></a>
<nav><a href="./">Home</a><a href="guide.html" aria-current="page">User guide</a><a href="https://github.com/youssef-mhmd/edits">Source</a></nav></div></header>
<main class="wrap guide">
<aside><nav aria-label="Contents"><p>Contents</p><ol>TOC</ol></nav></aside>
<article><h1>TITLE</h1>
BODY
</article>
</main>
<footer class="foot"><div class="wrap">edits is open source under the Apache 2.0 licence.</div></footer>
</body>
</html>
"""


def main():
    src, out = sys.argv[1], sys.argv[2]
    title, body, toc = convert(open(src, encoding="utf-8").read())
    items = "".join(f'<li><a href="#{k}">{html.escape(v)}</a></li>' for k, v in toc)
    page = PAGE.replace("TOC", items).replace("TITLE", html.escape(title)).replace("BODY", body)
    with open(out, "w", encoding="utf-8", newline="") as f:
        f.write(page)


if __name__ == "__main__":
    main()
