#!/bin/bash
set -euo pipefail

repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
architecture=${1:-arm64}
mode=${2:-build}
case "$architecture" in
  arm64) rust_arch=aarch64; sdk_cache=sdk ;;
  x64) rust_arch=x86_64; sdk_cache=sdk-x64 ;;
  *) printf 'Usage: %s [arm64|x64] [dev|build|release|test]\n' "$0" >&2; exit 2 ;;
esac
target=$rust_arch-pc-windows-msvc
case "$mode" in
  dev|build|release|test) ;;
  *) printf 'Usage: %s [arm64|x64] [dev|build|release|test]\n' "$0" >&2; exit 2 ;;
esac

export XWIN_ARCH=$rust_arch
export XWIN_CACHE_DIR="${XWIN_CACHE_DIR:-$repo_root/app/src-tauri/target/windows-cross/$sdk_cache}"

# Tauri launches cargo-xwin by name. Keep the caller's PATH first, then
# look in Cargo's install directory and the project's local tool directory.
if ! command -v cargo-xwin >/dev/null; then
  cargo_root=${CARGO_INSTALL_ROOT:-${CARGO_HOME:-$HOME/.cargo}}
  export PATH="$PATH:$cargo_root/bin:$repo_root/app/src-tauri/target/windows-cross/tools/bin"
  if ! command -v cargo-xwin >/dev/null; then
    printf '%s\n' 'Missing cargo-xwin. Install it with: cargo install --locked cargo-xwin' >&2
    exit 1
  fi
fi

# ring uses the plain clang driver for Windows ARM64 even when cargo-xwin
# selects clang-cl. Translate the SDK include option for that driver only.
if [[ $architecture == arm64 ]]; then
  export EXPANSE_CROSS_CLANG
  EXPANSE_CROSS_CLANG=$(command -v clang)
  wrapper_dir=$(mktemp -d "${TMPDIR:-/tmp}/expanse-cross-clang.XXXXXX")
  trap 'rm -rf -- "$wrapper_dir"' EXIT
  cat >"$wrapper_dir/clang" <<'SH'
#!/bin/bash
args=()
for arg in "$@"; do
  if [[ $arg == /imsvc ]]; then
    args+=(-isystem)
  else
    args+=("$arg")
  fi
done
exec "$EXPANSE_CROSS_CLANG" "${args[@]}"
SH
  chmod +x "$wrapper_dir/clang"
  export PATH="$wrapper_dir:$PATH"
fi

cd "$repo_root/app"
python3 ../scripts/sync-app-version.py --check
case "$mode" in
  dev|build) npm run tauri -- build --debug --runner cargo-xwin --target "$target" --bundles nsis -- --locked ;;
  release) npm run tauri -- build --runner cargo-xwin --target "$target" --bundles nsis -- --locked ;;
  test) cargo xwin test --locked --no-run --target "$target" --manifest-path src-tauri/Cargo.toml ;;
esac
