#!/bin/bash
set -euo pipefail

source "$(dirname "${BASH_SOURCE[0]}")/build-messages.sh"

EXPANSE_NODE_VERSION=24.22.3
EXPANSE_RUST_VERSION=1.97.1
EXPANSE_REPO_ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
EXPANSE_TOOL_ROOT="$EXPANSE_REPO_ROOT/app/src-tauri/target/macos-local/toolchains"

expanse_die() {
  expanse_build_log error "$*" >&2
  exit 1
}

expanse_install_node() (
  mkdir -p "$EXPANSE_TOOL_ROOT"
  temp_dir=$(mktemp -d "$EXPANSE_TOOL_ROOT/.node.XXXXXXXX")
  trap 'rm -rf "$temp_dir"' EXIT
  cd "$temp_dir"
  archive="$EXPANSE_NODE_DIST.tar.gz"
  base_url="https://nodejs.org/dist/v$EXPANSE_NODE_VERSION"
  curl --fail --silent --show-error --location -O "$base_url/$archive"
  curl --fail --silent --show-error --location -O "$base_url/SHASUMS256.txt"
  awk -v archive="$archive" '$2 == archive { print; found=1 } END { exit !found }' SHASUMS256.txt > node.sha256
  shasum -a 256 -c node.sha256
  tar -xzf "$archive"
  mv "$EXPANSE_NODE_DIST" "$EXPANSE_TOOL_ROOT/"
)

expanse_install_local_rustup() (
  mkdir -p "$EXPANSE_TOOL_ROOT"
  temp_dir=$(mktemp -d "$EXPANSE_TOOL_ROOT/.rustup.XXXXXXXX")
  trap 'rm -rf "$temp_dir"' EXIT
  cd "$temp_dir"
  base_url="https://static.rust-lang.org/rustup/dist/$1"
  curl --fail --silent --show-error --location -O "$base_url/rustup-init"
  curl --fail --silent --show-error --location -O "$base_url/rustup-init.sha256"
  shasum -a 256 -c rustup-init.sha256
  chmod +x rustup-init
  ./rustup-init -y --no-modify-path --default-toolchain none
)

expanse_require_rust_target() {
  local mode=$1 target=$2
  if ! rustup target list --installed | grep -Fxq "$target"; then
    [[ $mode == install ]] ||
      expanse_die "Missing Rust target $target. Run ./scripts/install-dev-deps.sh for the host target or add --release-targets for both macOS targets."
    rustup target add "$target"
  fi
}

expanse_configure_toolchain() {
  local mode=$1
  [[ $(uname -s) == Darwin ]] || expanse_die 'These scripts build the macOS app. Run them on a Mac.'
  local node_arch host_target
  case "$(uname -m)" in
    arm64) host_target=aarch64-apple-darwin; node_arch=arm64 ;;
    x86_64) host_target=x86_64-apple-darwin; node_arch=x64 ;;
    *) expanse_die 'Unsupported macOS architecture.' ;;
  esac
  EXPANSE_TARGET=${2:-$host_target}
  case $EXPANSE_TARGET in
    aarch64-apple-darwin|x86_64-apple-darwin) ;;
    *) expanse_die "Unsupported macOS build target: $EXPANSE_TARGET" ;;
  esac
  DEVELOPER_DIR=${DEVELOPER_DIR:-$(xcode-select -p 2>/dev/null || true)}
  export DEVELOPER_DIR
  xcrun --sdk macosx --find clang >/dev/null 2>&1 || \
    expanse_die 'The macOS SDK is missing. Install Xcode Command Line Tools with xcode-select --install, or set DEVELOPER_DIR to an installed Xcode.'

  EXPANSE_NODE_DIST="node-v$EXPANSE_NODE_VERSION-darwin-$node_arch"
  local node_bin
  if command -v node >/dev/null && [[ $(node --version) == "v$EXPANSE_NODE_VERSION" ]]; then
    node_bin=$(node -p 'require("path").dirname(process.execPath)')
  else
    node_bin="${NVM_DIR:-$HOME/.nvm}/versions/node/v$EXPANSE_NODE_VERSION/bin"
    if [[ ! -x "$node_bin/node" || ! -x "$node_bin/npm" ]]; then
      node_bin="$EXPANSE_TOOL_ROOT/$EXPANSE_NODE_DIST/bin"
      if [[ ! -x "$node_bin/node" || ! -x "$node_bin/npm" ]]; then
        [[ $mode == install ]] || expanse_die 'Run ./scripts/install-dev-deps.sh to install the pinned Node.js version.'
        expanse_install_node
      fi
    fi
  fi
  [[ -x "$node_bin/npm" ]] || expanse_die "npm is missing from $node_bin."
  export PATH="$node_bin:$PATH"
  [[ $(node --version) == "v$EXPANSE_NODE_VERSION" ]] || expanse_die 'Unexpected Node.js version.'

  local rustup_path
  rustup_path=$(command -v rustup || true)
  if [[ -z $rustup_path && -x "${CARGO_HOME:-$HOME/.cargo}/bin/rustup" ]]; then
    rustup_path="${CARGO_HOME:-$HOME/.cargo}/bin/rustup"
  fi
  if [[ -z $rustup_path ]]; then
    export CARGO_HOME="$EXPANSE_TOOL_ROOT/cargo"
    export RUSTUP_HOME="$EXPANSE_TOOL_ROOT/rustup"
    rustup_path="$CARGO_HOME/bin/rustup"
    if [[ ! -x $rustup_path ]]; then
      [[ $mode == install ]] || expanse_die 'Run ./scripts/install-dev-deps.sh to install the project Rust toolchain.'
      expanse_install_local_rustup "$host_target"
    fi
  fi
  export PATH="$(dirname "$rustup_path"):$PATH"

  local toolchain=$EXPANSE_RUST_VERSION
  local stable_version
  if ! rustup run "$toolchain" rustc --version >/dev/null 2>&1; then
    stable_version=$(rustup run stable rustc --version 2>/dev/null || true)
    if [[ $stable_version == "rustc $EXPANSE_RUST_VERSION "* ]]; then
      toolchain=stable
    else
      [[ $mode == install ]] || expanse_die 'Run ./scripts/install-dev-deps.sh to install the pinned Rust version.'
      rustup toolchain install "$toolchain" --profile minimal --no-self-update
    fi
  fi
  export RUSTUP_TOOLCHAIN="$toolchain"
  [[ $(rustc --version) == "rustc $EXPANSE_RUST_VERSION "* ]] || expanse_die 'Unexpected Rust version.'
  expanse_require_rust_target "$mode" "$EXPANSE_TARGET"
}

if [[ ${BASH_SOURCE[0]} == "$0" ]]; then
  [[ $# == 0 || ( $# == 1 && $1 == --release-targets ) ]] ||
    expanse_die 'Usage: ./scripts/install-dev-deps.sh [--release-targets]'
  expanse_configure_toolchain install
  targets=("$EXPANSE_TARGET")
  if [[ $# == 1 ]]; then
    targets=(aarch64-apple-darwin x86_64-apple-darwin)
    for target in "${targets[@]}"; do
      if [[ $target != "$EXPANSE_TARGET" ]]; then
        expanse_require_rust_target install "$target"
      fi
    done
  fi
  cd "$EXPANSE_REPO_ROOT/app"
  npm ci --no-audit --no-fund
  for target in "${targets[@]}"; do
    cargo fetch --locked --target "$target" --manifest-path src-tauri/Cargo.toml
  done
  expanse_build_log ready "${targets[*]} (macOS SDK $(xcrun --sdk macosx --show-sdk-version))"
  node --version
  npm --version
  rustc --version
  npm run tauri -- --version
fi
