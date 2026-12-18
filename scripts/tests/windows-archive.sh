#!/bin/bash
# Run the real build menu with a stand-in for Tauri, without compiling release binaries.
set -euo pipefail
root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)
temp=$(mktemp -d "${TMPDIR:-/tmp}/expanse-archive.XXXXXXXX")
trap 'rm -rf -- "$temp"' EXIT
repo="$temp/project with spaces"
mkdir -p "$repo/scripts" "$repo/app" "$temp/bin"
cp "$root/build-app.sh" "$repo/"
cp "$root"/scripts/{build-app.sh,build-messages.sh,build-windows-cross.sh,install-dev-deps.sh,sync-app-version.py} "$repo/scripts/"
cp "$root/app"/package*.json "$repo/app/"
ln -s "$root/app/src-tauri" "$repo/app/src-tauri"
export CARGO_TARGET_DIR="$temp/custom target"
export PATH="$temp/bin:$PATH"
ln -s /usr/bin/false "$temp/bin/cargo-xwin"
# Reproduce cargo-xwin adding Homebrew LLVM ahead of the ARM64 clang wrapper.
case $(uname -sm) in
  "Darwin arm64") export LLVM_BIN=/opt/homebrew/opt/llvm/bin ;;
  "Darwin x86_64") export LLVM_BIN=/usr/local/opt/llvm/bin ;;
esac
if [[ -n ${LLVM_BIN:-} && -x $LLVM_BIN/clang ]]; then
  export PATH=${PATH//"$LLVM_BIN:"/}
fi
cat > "$temp/bin/npm" <<'STUB'
#!/bin/bash
set -eu
[[ ${SKIP_BUNDLE:-} != yes ]] || exit 0
[[ " $* " == *" --target $XWIN_ARCH-pc-windows-msvc --bundles nsis "* ]]
case " $* " in *' --debug '*) profile=debug ;; *) profile=release ;; esac
case "$XWIN_ARCH" in x86_64) arch=x64 ;; aarch64) arch=arm64 ;; esac
if [[ $arch == arm64 && -n ${LLVM_BIN:-} && -x $LLVM_BIN/clang ]]; then
  [[ :$PATH: == *":$LLVM_BIN:"* ]] || export PATH="$LLVM_BIN:$PATH"
  clang --target=aarch64-pc-windows-msvc /imsvc "$PWD" -x c -fsyntax-only - </dev/null
fi
dir="$CARGO_TARGET_DIR/$XWIN_ARCH-pc-windows-msvc/$profile/bundle/nsis"
mkdir -p "$dir"
version=$(node -p 'require("./package.json").version')
echo "$profile $arch" > "$dir/Expanse_${version}_${arch}-setup.exe"
echo old > "$dir/Expanse_0.0.0_${arch}-setup.exe"
STUB
chmod +x "$temp/bin/npm"
cd "$repo"
version=$(node -p 'require("./app/package.json").version')
check_menu() {
  local choice=$1 mode=$2 profile=$3
  shift 3
  local start="$repo"
  if (( choice >= 9 )); then start="$repo/scripts"; fi
  (cd "$start" && ./build-app.sh <<< "$choice" >/dev/null)
  local dirs=(dist/expanse-"$version"-windows-"$mode"-*)
  [[ ${#dirs[@]} == 1 && -d ${dirs[0]} ]] || { echo "Missing $mode archive" >&2; exit 1; }
  (
    cd "${dirs[0]}"
    files=(*.exe)
    [[ ${#files[@]} == $# && $(wc -l < SHA256SUMS.txt) -eq $# ]]
    for arch; do
      [[ $(cat "Expanse_${version}_${arch}-setup.exe") == "$profile $arch" ]]
    done
    shasum -a 256 -c SHA256SUMS.txt
  )
  mv "${dirs[0]}" "$temp/menu-$choice"
}

check_menu 6 release release x64
check_menu 7 release release arm64
check_menu 8 release release x64 arm64
check_menu 9 dev debug x64
check_menu 10 dev debug arm64
check_menu 11 dev debug x64 arm64
if SKIP_BUNDLE=yes ./scripts/build-windows-cross.sh x64 dev >/dev/null 2>&1; then
  echo 'Accepted a stale installer' >&2
  exit 1
fi
./scripts/build-windows-cross.sh x64 >/dev/null
./scripts/build-windows-cross.sh x64 dev >/dev/null
dirs=(dist/expanse-"$version"-windows-dev-*)
[[ ${#dirs[@]} == 2 ]]
