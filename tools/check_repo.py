"""Offline checks for a checkout, unpacked source kit or portable directory (Python 3.11+)."""

from functools import cache
from hashlib import file_digest
from pathlib import Path
from urllib.parse import unquote, urlsplit
import json
import os
import re
import sys
import unicodedata

ROOT = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else Path(__file__).resolve().parents[1]
LINKS = re.compile(r'\]\(([^()\n]+)\)|(?:href|src|srcset)="([^"]+)"')
problems = []


def lines(page):
    fence = None
    for number, line in enumerate(page.read_text(encoding="utf-8-sig").splitlines(), 1):
        marker = line.lstrip()[:3]
        if marker in ("~~~", "```"):
            if fence in (None, marker):
                fence = None if fence else marker
        elif not fence:
            yield number, line


@cache
def anchors(page):
    # Headings in the project use plain text, inline code and links.
    result = set()
    for _, line in lines(page):
        if not re.match(r"^#{1,6} ", line):
            continue
        title = re.sub(r"\[(.+?)\]\(.*?\)", r"\1", line.lstrip("# ").strip().lower())
        slug = "".join(c for c in title if c in " -_　" or unicodedata.category(c)[0] in "LMN")
        key = re.sub("[ 　]", "-", slug)
        unique, i = key, 0
        while unique in result:
            i += 1
            unique = f"{key}-{i}"
        result.add(unique)
    return result


def check_docs(page):
    count = 0
    for n, line in lines(page):
        for link, html in LINKS.findall(line):
            ref = link or html
            url = urlsplit(ref)
            if url.scheme in ("http", "https", "mailto"):
                continue
            count += 1
            path = (page.parent / unquote(url.path)).resolve() if url.path else page
            if not path.is_relative_to(ROOT) or not path.exists():
                problems.append(f"{page.relative_to(ROOT)}:{n}: missing {ref}")
            elif url.fragment and path.suffix == ".md" and unquote(url.fragment) not in anchors(path):
                problems.append(f"{page.relative_to(ROOT)}:{n}: unknown heading {ref}")
    return count


@cache
def sha256(path):
    with path.open("rb") as source:
        return file_digest(source, "sha256").hexdigest()


def check_project(project):
    for item in json.loads(project.read_bytes())["assets"]:
        raw = item["path"]
        source = (project.parent / raw).resolve()
        if (Path(raw).is_absolute() or not source.is_relative_to(ROOT / "sample")
                or not source.is_file()):
            problems.append(f"{project.relative_to(ROOT)}: missing or non-portable media {raw}")
        elif item.get("digest") and sha256(source) != item["digest"]:
            problems.append(f"{project.relative_to(ROOT)}: source changed {raw}")


pages = projects = links = 0
for here, folders, files in os.walk(ROOT):
    folders[:] = [p for p in folders if p not in {
        ".git", ".ai-work", "target", "node_modules", ".venv", "sources", "licenses", "dist", "out"
    }]
    for filename in files:
        path = Path(here) / filename
        if path.suffix == ".md":
            links += check_docs(path)
            pages += 1
        elif path.suffix == ".fw" and path.is_relative_to(ROOT / "sample"):
            check_project(path)
            projects += 1
if not pages or not projects:
    problems.append("Expected guides and sample projects in " + str(ROOT))
print(f"{pages} Markdown files, {links} local links, {projects} sample projects")
if problems:
    sys.exit("\n".join(problems))
