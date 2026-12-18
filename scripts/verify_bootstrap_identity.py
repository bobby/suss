#!/usr/bin/env python3
"""Exercise the actual compiled Cargo build script's bootstrap identity inputs.

Usage: verify_bootstrap_identity.py MANIFEST, a freshly generated bootstrap
manifest (runtime.edn); its compiler identity is the expected one. The build
script exercised is suss-compile-generator's, which computes the same identity
as suss-compile's without generating artifacts (#383)."""
import sys
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile


ROOT = Path(__file__).resolve().parents[1]
PREFIX = "cargo:rustc-env=SUSS_COMPILER_SOURCE_SHA256="
# Discover external guest inputs independently from the build script.
GUEST_INPUTS = sorted({
    path
    for source in (ROOT / "crates/suss-compile/src").rglob("*.rs")
    for path in re.findall(r'docs/compatibility/[^"]+?\.sus', source.read_text())
})
ASSETS = (
    *GUEST_INPUTS,
    "crates/suss-compile/src/portable/stdlib/async.sus",
    "crates/suss-compile/src/portable/stdlib/async-macros.sus",
    "runtime/numeric/artifact/numeric.wasm", "runtime/numeric/artifact/manifest.json",
    "docs/roadmap/wasi-wit-lock.json",
    *(f"vendor/wasi/wasi-wit-0.3.1/{path}" for path in (
        "cli/cli.wit", "cli/deps/clocks.wit", "cli/deps/filesystem.wit",
        "cli/deps/random.wit", "cli/deps/sockets.wit",
        "clocks/clocks.wit", "filesystem/filesystem.wit", "http/http.wit",
        "random/random.wit", "sockets/sockets.wit",
    )),
)


def fingerprint(builder, root):
    result = subprocess.run(
        [str(builder)],
        env={**os.environ, "CARGO_MANIFEST_DIR": str(root / "crates/suss-compile-generator")},
        capture_output=True, text=True, check=True,
    )
    identities = [line.removeprefix(PREFIX) for line in result.stdout.splitlines()
                  if line.startswith(PREFIX)]
    if len(identities) != 1:
        raise RuntimeError("build script did not emit exactly one compiler identity")
    return identities[0]


def copy_inputs(destination):
    for name in ("suss-core", "suss-reader", "suss-compile"):
        target = destination / "crates" / name
        shutil.copytree(ROOT / "crates" / name / "src", target / "src")
        shutil.copyfile(ROOT / "crates" / name / "Cargo.toml", target / "Cargo.toml")
    for relative in ("Cargo.toml", "Cargo.lock", "crates/suss-compile/build.rs",
                     "crates/suss-compile/build_identity.rs", *ASSETS):
        target = destination / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(ROOT / relative, target)


def main():
    if len(sys.argv) != 2:
        raise RuntimeError("usage: verify_bootstrap_identity.py GENERATED-RUNTIME-MANIFEST")
    manifest = Path(sys.argv[1]).read_text()
    # The canonical EDN manifest (#299) has one quoted digest for this key.
    found = re.findall(r':compiler-source-sha256 "([0-9a-f]{64})"', manifest)
    if len(found) != 1:
        raise RuntimeError("runtime.edn does not record exactly one compiler identity")
    expected = found[0]
    # The build script Cargo compiled for this checkout, as Cargo reports it:
    # its build-script layout is internal and changed in Cargo 1.100, so the
    # path comes from `--message-format=json`, not a glob (#383). The build is
    # already up to date, so this only reports it.
    output = subprocess.run(
        ["cargo", "build", "--profile", "test", "--locked", "-p", "suss-compile-generator",
         "--message-format=json"],
        cwd=ROOT, capture_output=True, text=True, check=True,
    ).stdout
    candidates = []
    for line in output.splitlines():
        message = json.loads(line)
        if (message.get("reason") == "compiler-artifact"
                and "custom-build" in message["target"]["kind"]
                and message["target"]["src_path"].endswith("suss-compile-generator/build.rs")):
            candidates.extend(Path(name) for name in message["filenames"])
    identities = {path: fingerprint(path, ROOT) for path in candidates}
    builders = [path for path, identity in identities.items() if identity == expected]
    if not builders:
        found = "\n".join(f"  {path}: {identity}" for path, identity in identities.items()) or "  (none)"
        raise RuntimeError(
            f"no compiled build script matches the generated compiler identity {expected}; found:\n{found}")
    builder = builders[0]
    with tempfile.TemporaryDirectory(prefix="suss-bootstrap-identity-") as directory:
        first = Path(directory) / "first"
        second = Path(directory) / "different-checkout"
        copy_inputs(first)
        copy_inputs(second)
        if fingerprint(builder, first) != expected or fingerprint(builder, second) != expected:
            raise RuntimeError("compiler identity depends on the checkout location")
        for relative in ASSETS:
            asset = first / relative
            original = asset.read_bytes()
            asset.write_bytes(original + b"changed runtime dependency")
            if fingerprint(builder, first) == expected:
                raise RuntimeError(f"compiler identity ignores {relative}")
            asset.write_bytes(original)
        if fingerprint(builder, first) != expected:
            raise RuntimeError("restoring runtime assets did not restore identity")
    print("compiled build-script identity: checkout-independent; embedded libraries, numeric assets and pinned command WIT graph invalidate")


if __name__ == "__main__":
    main()
