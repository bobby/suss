#!/usr/bin/env python3
"""Verify the Suss user-facing docsite structure, internal links, and optional CLI snippets."""

import argparse
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent
SRC = ROOT / "src"
LINK_RE = re.compile(r"\[[^\]]*\]\(([^)]+)\)")


def check_summary_and_links() -> list[str]:
    errors: list[str] = []
    summary = SRC / "SUMMARY.md"
    if not summary.is_file():
        return [f"Missing {summary}"]

    summary_text = summary.read_text(encoding="utf-8")
    listed = set(re.findall(r"\(([^)#]+\.md)\)", summary_text))
    actual = {p.relative_to(SRC).as_posix() for p in SRC.rglob("*.md") if p.name != "SUMMARY.md"}

    missing_from_summary = sorted(actual - listed)
    missing_files = sorted(listed - actual)
    for rel in missing_from_summary:
        errors.append(f"Doc page not listed in SUMMARY.md: {rel}")
    for rel in missing_files:
        errors.append(f"SUMMARY.md references missing file: {rel}")

    for md in sorted(SRC.rglob("*.md")):
        text = md.read_text(encoding="utf-8")
        # Strip fenced code blocks so code examples aren't parsed as Markdown links.
        stripped = re.sub(r"```.*?```", "", text, flags=re.S)
        for target in LINK_RE.findall(stripped):
            target = target.strip()
            if not target or target.startswith(("http://", "https://", "mailto:", "#")):
                continue
            path_part = target.split("#", 1)[0]
            if not path_part:
                continue
            resolved = (md.parent / path_part).resolve()
            if not resolved.exists():
                errors.append(f"{md.relative_to(ROOT)}: broken relative link -> {target}")

    return errors


def check_quickstart_snippets(suss_bin: str) -> list[str]:
    errors: list[str] = []
    checks = [
        ("(+ 1 2 3)", "6"),
        ("(= (+ 0.1M 0.2M) 0.3M)", "true"),
        ("(+ 1/3 2/3)", "1N"),
    ]
    for expr, expected in checks:
        proc = subprocess.run(
            [suss_bin, "-e", expr],
            capture_output=True,
            text=True,
        )
        if proc.returncode != 0:
            errors.append(f"suss -e {expr!r} failed ({proc.returncode}): {proc.stderr.strip()}")
            continue
        got = proc.stdout.strip()
        if got != expected:
            errors.append(f"suss -e {expr!r}: expected {expected!r}, got {got!r}")
    return errors


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--suss", help="Optional path to suss binary to execute quickstart snippets")
    args = parser.parse_args()

    errors = check_summary_and_links()
    if args.suss:
        errors.extend(check_quickstart_snippets(args.suss))

    if errors:
        for e in errors:
            print(f"ERROR: {e}", file=sys.stderr)
        return 1

    print("Docsite verification passed.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
