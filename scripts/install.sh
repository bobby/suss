#!/bin/sh
# Install a prebuilt Suss binary from GitHub Releases (or a local archive for testing).
#
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/bobby/suss/main/scripts/install.sh | sh
#   sh scripts/install.sh [--version v0.1.0-alpha] [--dir ~/.local/bin]
#   sh scripts/install.sh --archive FILE.tar.gz --checksum FILE.sha256 [--dir DIR]
set -eu

REPO="bobby/suss"
VERSION="latest"
INSTALL_DIR="${SUSS_INSTALL_DIR:-$HOME/.local/bin}"
LOCAL_ARCHIVE=""
LOCAL_CHECKSUM=""

usage() {
  cat <<'EOF'
Install a prebuilt Suss binary from GitHub Releases (or a local archive for testing).

Usage:
  curl -fsSL https://raw.githubusercontent.com/bobby/suss/main/scripts/install.sh | sh
  sh scripts/install.sh [--version v0.1.0-alpha] [--dir ~/.local/bin]
  sh scripts/install.sh --archive FILE.tar.gz --checksum FILE.sha256 [--dir DIR]
EOF
}

require_value() {
  if [ "$2" -lt 2 ]; then
    echo "Option $1 requires a value" >&2
    exit 1
  fi
}

while [ $# -gt 0 ]; do
  case "$1" in
    --version)
      require_value "$1" "$#"
      VERSION="$2"
      shift 2
      ;;
    --dir)
      require_value "$1" "$#"
      INSTALL_DIR="$2"
      shift 2
      ;;
    --archive)
      require_value "$1" "$#"
      LOCAL_ARCHIVE="$2"
      shift 2
      ;;
    --checksum)
      require_value "$1" "$#"
      LOCAL_CHECKSUM="$2"
      shift 2
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 1
      ;;
  esac
done

detect_target() {
  os="$(uname -s)"
  arch="$(uname -m)"
  case "${os}:${arch}" in
    Darwin:arm64|Darwin:aarch64) echo "aarch64-apple-darwin" ;;
    Linux:x86_64|Linux:amd64) echo "x86_64-unknown-linux-gnu" ;;
    Linux:aarch64|Linux:arm64) echo "aarch64-unknown-linux-gnu" ;;
    *)
      echo "Unsupported platform: ${os} ${arch}" >&2
      echo "Build from source with: cargo build --release --locked -p suss-cli --bin suss" >&2
      exit 1
      ;;
  esac
}

verify_sha256() {
  archive_path="$1"
  expected="$(awk 'NR==1 {print $1}' "$2")"
  if command -v sha256sum >/dev/null 2>&1; then
    actual="$(sha256sum "$archive_path" | awk '{print $1}')"
  elif command -v shasum >/dev/null 2>&1; then
    actual="$(shasum -a 256 "$archive_path" | awk '{print $1}')"
  else
    echo "Neither sha256sum nor shasum found; cannot verify download checksum" >&2
    exit 1
  fi
  if [ "$expected" != "$actual" ]; then
    echo "Checksum mismatch for $archive_path (expected $expected, got $actual)" >&2
    exit 1
  fi
}

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

if [ -n "$LOCAL_ARCHIVE" ]; then
  archive_path="$LOCAL_ARCHIVE"
  if [ -n "$LOCAL_CHECKSUM" ]; then
    verify_sha256 "$archive_path" "$LOCAL_CHECKSUM"
  fi
else
  target="$(detect_target)"
  if [ "$VERSION" = "latest" ]; then
    tag="$(curl -fsSL "https://api.github.com/repos/${REPO}/releases/latest" \
      | sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)"
    if [ -z "$tag" ]; then
      echo "Could not resolve latest release tag from GitHub" >&2
      exit 1
    fi
  else
    tag="$VERSION"
  fi
  archive_name="suss-${tag}-${target}.tar.gz"
  base_url="https://github.com/${REPO}/releases/download/${tag}"
  archive_path="${tmp}/${archive_name}"
  checksum_path="${tmp}/${archive_name}.sha256"
  echo "Downloading ${base_url}/${archive_name}..."
  curl -fsSL "${base_url}/${archive_name}" -o "$archive_path"
  curl -fsSL "${base_url}/${archive_name}.sha256" -o "$checksum_path"
  verify_sha256 "$archive_path" "$checksum_path"
fi

mkdir -p "$INSTALL_DIR"
INSTALL_DIR="$(cd "$INSTALL_DIR" && pwd)"
tar -xzf "$archive_path" -C "$tmp"
staging="${INSTALL_DIR}/.suss.tmp.$$"
cp "${tmp}/suss" "$staging"
chmod +x "$staging"
mv -f "$staging" "${INSTALL_DIR}/suss"

echo "Installed suss to ${INSTALL_DIR}/suss"
echo "Preparing the Suss runtime. This can take a minute..."
# Source commands and compiled programs each use their own form of the core.
echo '(ns prepare) (defn -main [& _] nil)' > "${tmp}/prepare.sus"
(cd "$tmp" && suss="${INSTALL_DIR}/suss" && "$suss" -e nil >/dev/null \
  && "$suss" compile prepare.sus --main prepare -o prepare.wasm >/dev/null && "$suss" run prepare.wasm) \
  || echo "Could not prepare the runtime. The first suss command will do it instead." >&2
case ":${PATH}:" in
  *":${INSTALL_DIR}:"*) ;;
  *) echo "Add ${INSTALL_DIR} to your PATH to run 'suss' directly." ;;
esac
