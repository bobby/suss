# Installation

Suss ships as a single native binary (`suss`) with an embedded Wasmtime runtime. **No JVM, Node.js, or Rust toolchain is required to run or compile Suss.**

## Quick Install (macOS & Linux)

These commands install the latest Developer Preview release. It supports Apple Silicon Macs, and Linux on x86-64 and Arm64 with glibc 2.34 or later (for example, Ubuntu 22.04 or Debian 12). The installer also prepares the runtime, which can take a minute.

```sh
curl -fsSL https://raw.githubusercontent.com/bobby/suss/main/scripts/install.sh | sh
export PATH="$HOME/.local/bin:$PATH"
```

Or download a versioned release archive and verify its SHA-256 checksum directly from [GitHub Releases](https://github.com/bobby/suss/releases).

*(A Homebrew formula template is maintained in `packaging/homebrew/suss.rb` for future tap publication.)*

## Verify Your Installation

Run `suss doctor` from any directory:

```sh
suss doctor
```

`suss doctor` checks:
- Every stable world in the pinned WASI 0.3.1 package graph against the embedded Wasmtime host.
- Optional WASI interfaces (such as `wasi:clocks/timezone@0.3.1`).
- Optional **Binaryen** (`wasm-opt` / `wasm-merge` ≥ 133) availability for `--optimize`.

## Optional: Binaryen for `--optimize`

Unoptimized builds (`suss compile`) need no external tools. To enable whole-component merging and optimization (`suss compile --optimize`), install **Binaryen 133 or later**:

- **macOS (Homebrew):** `brew install binaryen`
- **Linux:** Download and extract the `x86_64-linux` or `aarch64-linux` archive from [Binaryen 133](https://github.com/WebAssembly/binaryen/releases/tag/version_133). Add its `bin` directory to `PATH` or use the custom path below.
- **Custom path:** set `SUSS_WASM_OPT=/path/to/wasm-opt` (with `wasm-merge` in the same directory)

Run `suss doctor` again to check the versions of both tools.

## Building from Source

Building from source requires Rust edition 2024 (Rust 1.98+):

```sh
git clone https://github.com/bobby/suss.git
cd suss
cargo build --release --locked -p suss-cli --bin suss
export PATH="$PWD/target/release:$PATH"
suss --version
```
