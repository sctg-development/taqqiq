#!/usr/bin/env python3
"""Checks the project rule "comments / code >= 30 %" on every source file.

Blank lines count for neither side. A line holding code followed by a comment
counts as code, so the figure is slightly pessimistic. Exits with status 1 if a
file is below the threshold, so that it can be used as a commit check.
"""
import pathlib
import sys

THRESHOLD = 0.30
# Markers of whole-line comments and of comment blocks, by file extension.
STYLES = {
    ".rs": ("//", None), ".toml": ("#", None), ".py": ("#", '"""'), ".sh": ("#", None), ".yml": ("#", None), ".yaml": ("#", "*/}}"),
    ".php": ("//", "*/"), ".tpl": ("#", "*/}}"),
    ".ts": ("//", "*/"), ".tsx": ("//", "*/"), ".css": (None, "*/"),
}
ROOT = pathlib.Path(__file__).resolve().parent.parent
FILES = ["Cargo.toml", "web/vite.config.ts", *(str(p.relative_to(ROOT)) for d in ("src", "web/src", "scripts", "migration", ".github", ".github/workflows",
                                                                "charts/taqqiq-explorer", "charts/taqqiq-explorer/templates")
         for p in sorted((ROOT / d).glob("*")) if p.suffix in STYLES)]


def count(path):
    """Returns the numbers of comment and code lines of a file."""
    line_mark, block_end = STYLES[path.suffix]
    comments = code = 0
    inside = False
    for line in map(str.strip, path.read_text(encoding="utf-8").splitlines()):
        if not line:
            continue
        if inside:
            comments += 1
            inside = block_end not in line
        elif block_end == '"""' and line.startswith('"""'):
            comments += 1
            # A one-line docstring opens and closes on the same line.
            inside = line.count('"""') == 1
        # JSX comments are wrapped in braces: {/* ... */}
        elif block_end in ("*/", "*/}}") and line.startswith(("/*", "{/*", "{{/*")):
            comments += 1
            inside = block_end not in line
        elif line_mark and line.startswith(line_mark):
            comments += 1
        else:
            code += 1
    return comments, code


# Every file is listed, even when one fails, to show all that remains to be done.
failed = False
for name in FILES:
    comments, code = count(ROOT / name)
    # No source file is empty, so the division is always possible.
    ratio = comments / code
    failed |= ratio < THRESHOLD
    print(f"{'ok ' if ratio >= THRESHOLD else 'LOW'} {ratio:4.0%} {comments:4} / {code:4} {name}")
sys.exit(failed)
