# Installation

Suss ships as a single native binary (`suss`) with an embedded Wasmtime runtime. **No JVM, Node.js, or Rust toolchain is required to run or compile Suss.**

## Quick Install (macOS & Linux — Available Once First Release Tag Is Published)

> **Pre-release note:** Until the first tagged Developer Preview release is published on [GitHub Releases](https://github.com/bobby/suss/releases), build from source below. Once a release is published:

```sh
curl -fsSL https://raw.githubusercontent.com/bobby/suss/main/scripts/install.sh | sh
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
- **Ubuntu / Debian:** `sudo apt install binaryen` (or download a release archive from [WebAssembly/binaryen](https://github.com/WebAssembly/binaryen/releases))
- **Custom path:** set `SUSS_WASM_OPT=/path/to/wasm-opt` (with `wasm-merge` in the same directory)

## Building from Source

Building from source requires Rust edition 2024 (Rust 1.98+):

```sh
git clone https://github.com/bobby/suss.git
cd suss
cargo build --release --locked -p suss-cli --bin suss
./target/release/suss --version
```
