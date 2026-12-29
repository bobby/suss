#!/usr/bin/env python3
"""Verify the Suss user-facing docsite structure, internal links, and CLI/WIT snippets."""

import argparse
import pathlib
import re
import subprocess
import sys
import tempfile
import textwrap

ROOT = pathlib.Path(__file__).resolve().parent
SRC = ROOT / "src"
LINK_RE = re.compile(r"\[[^\]]*\]\(([^)]+)\)")
FENCE_RE = re.compile(r"```([a-zA-Z0-9_-]*)\n(.*?)```", re.S)


def extract_fences(md_path: pathlib.Path) -> list[tuple[str, str]]:
    text = md_path.read_text(encoding="utf-8")
    return [(lang.strip(), body) for lang, body in FENCE_RE.findall(text)]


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


def check_quickstart_and_wit_snippets(suss_bin: str) -> list[str]:
    errors: list[str] = []

    # 1. Quickstart `-e` expressions
    checks = [
        ("(+ 1 2 3)", "6"),
        ("(= (+ 0.1M 0.2M) 0.3M)", "true"),
        ("(+ 1/3 2/3)", "1N"),
    ]
    for expr, expected in checks:
        proc = subprocess.run([suss_bin, "-e", expr], capture_output=True, text=True)
        if proc.returncode != 0:
            errors.append(f"suss -e {expr!r} failed ({proc.returncode}): {proc.stderr.strip()}")
            continue
        got = proc.stdout.strip()
        if got != expected:
            errors.append(f"suss -e {expr!r}: expected {expected!r}, got {got!r}")

    # 2. Quickstart REPL block + WIT compile & run (`quickstart.md`)
    qs_fences = extract_fences(SRC / "quickstart.md")
    qs_clojure = [body for lang, body in qs_fences if lang == "clojure"]
    qs_wit = [body for lang, body in qs_fences if lang == "wit"]

    if len(qs_clojure) < 2 or len(qs_wit) < 1:
        errors.append("quickstart.md missing expected clojure/wit fenced code blocks")
    else:
        repl_proc = subprocess.run(
            [suss_bin, "repl"],
            input=qs_clojure[0],
            capture_output=True,
            text=True,
        )
        if repl_proc.returncode != 0 or "60.17M" not in repl_proc.stdout:
            errors.append(
                f"quickstart.md REPL snippet failed ({repl_proc.returncode}): "
                f"stdout={repl_proc.stdout!r} stderr={repl_proc.stderr!r}"
            )

        with tempfile.TemporaryDirectory(prefix="suss-docsite-qs-") as tmp:
            tmp_path = pathlib.Path(tmp)
            (tmp_path / "math.wit").write_text(qs_wit[0], encoding="utf-8")
            (tmp_path / "math.sus").write_text(qs_clojure[1], encoding="utf-8")
            comp = subprocess.run(
                [
                    suss_bin,
                    "compile",
                    str(tmp_path / "math.sus"),
                    "-w",
                    str(tmp_path / "math.wit"),
                    "--wit-world",
                    "api",
                    "-o",
                    str(tmp_path / "math.wasm"),
                ],
                capture_output=True,
                text=True,
            )
            if comp.returncode != 0:
                errors.append(f"quickstart.md WIT compile failed: {comp.stderr.strip()}")
            else:
                run = subprocess.run(
                    [suss_bin, "run", str(tmp_path / "math.wasm"), "--invoke", "add", "40", "2"],
                    capture_output=True,
                    text=True,
                )
                if run.returncode != 0 or run.stdout.strip() != "42":
                    errors.append(
                        f"quickstart.md WIT run failed ({run.returncode}): "
                        f"stdout={run.stdout!r} stderr={run.stderr!r}"
                    )

    # 3. WIT Interoperability guide (`wit-interop.md`) compile check
    wit_fences = extract_fences(SRC / "wit-interop.md")
    wit_blocks = [body for lang, body in wit_fences if lang == "wit"]
    clj_blocks = [body for lang, body in wit_fences if lang == "clojure"]
    if len(wit_blocks) < 1 or len(clj_blocks) < 1:
        errors.append("wit-interop.md missing expected wit/clojure fenced code blocks")
    else:
        with tempfile.TemporaryDirectory(prefix="suss-docsite-wit-") as tmp:
            tmp_path = pathlib.Path(tmp)
            (tmp_path / "api.wit").write_text(wit_blocks[0], encoding="utf-8")
            (tmp_path / "pricing.sus").write_text(clj_blocks[0], encoding="utf-8")
            comp = subprocess.run(
                [
                    suss_bin,
                    "compile",
                    str(tmp_path / "pricing.sus"),
                    "-w",
                    str(tmp_path / "api.wit"),
                    "--wit-world",
                    "engine",
                    "--export",
                    "suss:flagship/pricing#quote-order=pricing/quote-order",
                    "--export",
                    "suss:flagship/pricing#quote-order-async=pricing/quote-order-async",
                    "-o",
                    str(tmp_path / "pricing.wasm"),
                ],
                capture_output=True,
                text=True,
            )
            if comp.returncode != 0:
                errors.append(f"wit-interop.md WIT compile failed: {comp.stderr.strip()}")

    return errors


def check_projects(suss_bin: str) -> list[str]:
    """Follow the project guide: a new application, then a linked component."""
    fences = extract_fences(SRC / "projects.md")

    def block(lang: str, marker: str) -> str:
        found = [body for kind, body in fences if kind == lang and marker in body]
        if len(found) != 1:
            raise ValueError(f"projects.md needs one {lang} block with {marker}, found {len(found)}")
        return found[0]

    with tempfile.TemporaryDirectory(prefix="suss-docsite-projects-") as tmp:
        root = pathlib.Path(tmp)

        def suss(directory: str, *args: str) -> str:
            proc = subprocess.run([suss_bin, "-Srepro", "--offline", *args],
                                  cwd=root / directory, capture_output=True, text=True)
            if proc.returncode != 0:
                raise ValueError(f"projects.md: suss {' '.join(args)} failed: {proc.stderr.strip()}")
            return proc.stdout.strip()

        try:
            suss(".", "new", "app", "demo/hello")
            if (got := suss("hello", "-M:run")) != "42":
                raise ValueError(f"projects.md: the application printed {got!r}")
            suss("hello", "-A:test", "test")
            suss(".", "new", "component", "demo/answer")
            suss("answer", "compile", "--tree-shake")
            source = root / "consumer/src/demo/app.cljc"
            source.parent.mkdir(parents=True)
            source.write_text(block("clojure", "(ns demo.app"), encoding="utf-8")
            for name, lang, marker in [("api.wit", "wit", "world app"),
                                       ("deps.edn", "clojure", ":suss/components")]:
                (root / "consumer" / name).write_text(block(lang, marker), encoding="utf-8")
            suss("consumer", "compile", "--build", "app")
            if (got := suss("consumer", "run", "target/app.wasm", "--invoke", "run")) != "43":
                raise ValueError(f"projects.md: the linked component returned {got!r}")
        except ValueError as error:
            return [str(error)]
    return []


def check_compatibility(suss_bin: str) -> list[str]:
    """Run the published examples in order, including failed name lookups."""
    forms, expected, unresolved = [], [], []
    for lang, body in extract_fences(SRC / "compatibility.md"):
        if lang != "clojure":
            continue
        source, _, result = textwrap.dedent(body).strip().rpartition("\n")
        if not source:
            return ["Compatibility example lacks a source form"]
        if result.startswith(";; => "):
            expected.append(result.removeprefix(";; => "))
        elif match := re.match(r";; Unresolved Runtime name ([^\s.]+)\. ", result):
            unresolved.append(match[1])
        else:
            return [f"Missing compatibility expectation for {source}"]
        forms.append(source)
    if not expected or not unresolved:
        return ["Compatibility page must exercise working and excluded forms"]
    proc = subprocess.run([suss_bin, "repl"], input="\n".join(forms) + "\n",
                          capture_output=True, text=True)
    diagnostics = []
    for line in proc.stderr.splitlines():
        match = re.fullmatch(r"Error: Unresolved Runtime name (\S+?)\.? .*\(line \d+, column \d+\).*", line)
        if not match:
            return [f"Unexpected compatibility error: {line}"]
        diagnostics.append(match.group(1))
    if proc.returncode or proc.stdout.splitlines() != expected or diagnostics != unresolved:
        return [f"Compatibility REPL exited {proc.returncode}, expected {expected!r} and "
                f"unresolved {unresolved!r}, saw {proc.stdout!r} and {proc.stderr!r}"]
    return []


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--suss", help="Path to suss binary to execute quickstart, project, compatibility and WIT snippets")
    args = parser.parse_args()

    errors = check_summary_and_links()
    if args.suss:
        # Some checks run the binary from another directory.
        args.suss = str(pathlib.Path(args.suss).resolve())
        errors.extend(check_compatibility(args.suss))
        errors.extend(check_quickstart_and_wit_snippets(args.suss))
        errors.extend(check_projects(args.suss))

    if errors:
        for e in errors:
            print(f"ERROR: {e}", file=sys.stderr)
        return 1

    print("Docsite verification passed.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
