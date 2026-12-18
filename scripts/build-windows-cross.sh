#!/bin/bash
set -euo pipefail

repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
source "$repo_root/scripts/build-messages.sh"
usage="Usage: $0 [arm64|x64|both] [dev|build|release|test]"
case ${1:-arm64} in
  arm64|x64) architectures=("${1:-arm64}") ;;
  both) architectures=(x64 arm64) ;;
  *) echo "$usage" >&2; exit 2 ;;
esac
case ${2:-build} in
  dev|build) mode=dev; profile=debug ;;
  release) mode=release; profile=release ;;
  test) mode=test ;;
  *) echo "$usage" >&2; exit 2 ;;
esac

# Tauri launches cargo-xwin by name. Keep the caller's PATH first, then
# look in Cargo's install directory and the project's local tool directory.
if ! command -v cargo-xwin >/dev/null; then
  cargo_root=${CARGO_INSTALL_ROOT:-${CARGO_HOME:-$HOME/.cargo}}
  export PATH="$PATH:$cargo_root/bin:$repo_root/app/src-tauri/target/windows-cross/tools/bin"
  if ! command -v cargo-xwin >/dev/null; then
    expanse_build_log missing 'cargo-xwin → cargo install --locked cargo-xwin' >&2
    exit 1
  fi
fi

# ring uses the plain clang driver for Windows ARM64 even when cargo-xwin
# selects clang-cl. Translate the SDK include option for that driver only.
configure_arm64_clang() {
  # cargo-xwin prepends Homebrew LLVM if absent, bypassing our wrapper.
  # Put LLVM on PATH first so the wrapper stays ahead of it.
  local llvm_bin=''
  case $(uname -sm) in
    "Darwin arm64") llvm_bin=/opt/homebrew/opt/llvm/bin ;;
    "Darwin x86_64") llvm_bin=/usr/local/opt/llvm/bin ;;
  esac
  if [[ -n $llvm_bin && -x $llvm_bin/clang && :$PATH: != *":$llvm_bin:"* ]]; then
    export PATH="$llvm_bin:$PATH"
  fi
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
}

# Keep SDK selection and the clang wrapper local to one architecture.
build_target() (
  export XWIN_ARCH=$rust_arch
  export XWIN_CACHE_DIR="${XWIN_CACHE_DIR:-$repo_root/app/src-tauri/target/windows-cross/$sdk_cache}"
  if [[ $architecture == arm64 ]]; then
    configure_arm64_clang
  fi
  case "$mode" in
    dev) npm run tauri -- build --debug --runner cargo-xwin --target "$target" --bundles nsis -- --locked ;;
    release) npm run tauri -- build --runner cargo-xwin --target "$target" --bundles nsis -- --locked ;;
    test) cargo xwin test --locked --no-run --target "$target" --manifest-path src-tauri/Cargo.toml ;;
  esac || {
    status=$?
    expanse_build_log failed "$target ($status)" >&2
    exit "$status"
  }
)

# Tauri leaves earlier installers in the output directory, even for the same version.
installer_stamp() {
  node -e '
    const file = require("fs").lstatSync(process.argv[1], {bigint: true, throwIfNoEntry: false});
    if (file?.isFile() && file.size > 0) console.log(file.ino, file.mtimeNs);
  ' "$1"
}

cd "$repo_root/app"
python3 ../scripts/sync-app-version.py --check
if [[ $mode != test ]]; then
  version=$(node -p 'require("./package.json").version')
  product=$(node -p 'require("./src-tauri/tauri.conf.json").productName')
  target_dir=$(cd src-tauri && cargo metadata --no-deps --locked --format-version 1 |
    node -p 'JSON.parse(require("fs").readFileSync(0)).target_directory')
fi

archive=''
for architecture in "${architectures[@]}"; do
  case "$architecture" in
    arm64) rust_arch=aarch64; sdk_cache=sdk ;;
    x64) rust_arch=x86_64; sdk_cache=sdk-x64 ;;
  esac
  target=$rust_arch-pc-windows-msvc
  if [[ $mode == test ]]; then
    build_target
    continue
  fi

  filename="${product}_${version}_${architecture}-setup.exe"
  installer="$target_dir/$target/$profile/bundle/nsis/$filename"
  expanse_build_log build "Windows $mode ($architecture)"
  before=$(installer_stamp "$installer")
  build_target
  after=$(installer_stamp "$installer")
  if [[ -z $after || $after == "$before" ]]; then
    expanse_build_log no_installer "$installer" >&2
    exit 1
  fi

  if [[ -z $archive ]]; then
    mkdir -p "$repo_root/dist"
    archive=$(mktemp -d "$repo_root/dist/expanse-$version-windows-$mode-$(date +%Y%m%d-%H%M%S).XXXXXX")
  fi
  cp "$installer" "$archive/$filename"
  (cd "$archive" && shasum -a 256 "$filename" >> SHA256SUMS.txt)
  expanse_build_log installer "Windows $mode ($architecture) → $archive/$filename"
done
