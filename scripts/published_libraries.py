#!/usr/bin/env python3
"""Run the test suites of published libraries against their unmodified artifacts.

tests/libraries/published.json pins each artifact and the revision of its test
files. The library comes from Maven Central or Clojars exactly as published.
Its tests run twice: online, and then offline from the lock.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time
import urllib.request

ROOT = Path(__file__).resolve().parent.parent
LOCK = ROOT / "tests/libraries/published.json"
# A bound for a suite that does not end. The default compile limit is too low.
FUEL = "10000000000"


def fetch(url):
    for wait in (2, 10, None):
        try:
            with urllib.request.urlopen(url, timeout=60) as response:
                return response.read()
        except OSError:
            if wait is None:
                raise
            time.sleep(wait)


def form_end(text, start):
    """The end of the parenthesized form at `start`, which has no odd strings."""
    depth = 0
    for index in range(start, len(text)):
        if text[index] in "([{":
            depth += 1
        elif text[index] in ")]}":
            depth -= 1
            if depth == 0:
                return index + 1
    raise ValueError("unclosed ns form")


def adapt(text, edits):
    """Apply the recorded changes to a test file. The library is never changed."""
    if "ns" in edits:
        start = text.index("(ns ")
        text = text[:start] + edits["ns"] + text[form_end(text, start):]
    if "stop-before" in edits:
        text = text[:text.index(edits["stop-before"])]
    for old, new in edits.get("replace", {}).items():
        if old not in text:
            raise ValueError(f"nothing to replace: {old}")
        text = text.replace(old, new)
    return text


def prepare(library, project):
    tests = library["tests"]
    for source, file in tests["files"].items():
        data = fetch(f"https://raw.githubusercontent.com/{tests['repo']}/{tests['revision']}/{source}")
        digest = hashlib.sha256(data).hexdigest()
        if digest != file["sha256"]:
            raise ValueError(f"{source}: SHA-256 is {digest}, not {file['sha256']}")
        path = project / "test" / file["as"]
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(adapt(data.decode(), file.get("edits", {})))
    (project / "deps.edn").write_text(
        f'{{:deps {{{library["library"]} {{:mvn/version "{library["version"]}"}}}}\n'
        ' :aliases {:test {:extra-paths ["test"]}}}\n')


def summarize(output):
    """The tests that did not pass, and the numbers of tests and assertions."""
    failed = sorted(set(re.findall(r"^(?:ERROR|FAIL) in ([^\s:]+)", output, re.M)))
    ran = re.search(r"^Ran (\d+) tests containing (\d+) assertions", output, re.M)
    return failed, [int(ran[1]), int(ran[2])] if ran else None


def check(library, suss):
    with tempfile.TemporaryDirectory() as directory:
        project = Path(directory).resolve()
        prepare(library, project)
        environment = dict(os.environ, SUSS_GIT_DIR=str(project / "git"))
        run = lambda *arguments: subprocess.run(
            [suss, "-Srepro", *arguments], cwd=project, env=environment, capture_output=True, text=True)
        locked = run("-A:test", "deps", "lock")
        if locked.returncode:
            return [f"deps lock failed: {locked.stderr.strip()}"]
        problems = []
        namespaces = []
        for file in library["tests"]["files"].values():
            namespaces += ["-n", file["as"].rsplit(".", 1)[0].replace("/", ".").replace("_", "-")]
        for mode in ([], ["--offline", "--locked"]):
            result = run(*mode, "-A:test", "test", *namespaces, "--compile-fuel", FUEL, "--fuel", FUEL)
            failed, ran = summarize(result.stdout + result.stderr)
            expected = sorted(library.get("left-out", {}))
            if failed != expected or ran != library["ran"]:
                problems.append(f"{' '.join(mode) or 'online'}: ran {ran}, not {library['ran']}; "
                                f"failed {failed}, not {expected}\n{(result.stdout + result.stderr)[-3000:]}")
        return problems


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--suss", required=True, help="path to the suss binary")
    parser.add_argument("libraries", nargs="*", help="check only these libraries")
    options = parser.parse_args()
    suss = str(Path(options.suss).resolve())
    failed = False
    for library in json.loads(LOCK.read_text())["libraries"]:
        if options.libraries and library["library"] not in options.libraries:
            continue
        problems = check(library, suss)
        failed |= bool(problems)
        left_out = len(library.get("left-out", {}))
        print(f"{library['library']} {library['version']}: "
              + ("\n".join(problems) if problems else
                 f"{library['ran'][0] - left_out} of {library['ran'][0]} tests pass"), flush=True)
    return failed


if __name__ == "__main__":
    sys.exit(main())
