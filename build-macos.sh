#!/bin/bash
set -euo pipefail

source "$(dirname "${BASH_SOURCE[0]}")/install-dev-deps.sh"

case $# in
  0)
    printf '%s\n' '请选择 Yonder App 构建类型' '  1) dev 开发版' '  2) release 正式版（跳过 App 签名）' '  q) 退出'
    while true; do
      printf '请输入 [1/2/q]：'
      IFS= read -r choice || exit 1
      case $choice in
        1) mode=dev; break ;;
        2) mode=release; break ;;
        q|Q) exit 0 ;;
        *) printf '%s\n' '请输入 1、2 或 q。' ;;
      esac
    done
    ;;
  1) mode=$1 ;;
  *) yonder_die 'Usage: ./build-macos.sh [dev|release]' ;;
esac

case $mode in
  dev)
    profile=debug
    build_options=(--debug)
    ;;
  release)
    profile=release
    # Preserve the Mach-O linker's signature while omitting bundle signing.
    build_options=(--no-sign --no-binary-patching)
    ;;
  *) yonder_die 'Usage: ./build-macos.sh [dev|release]' ;;
esac

yonder_configure_toolchain check
cd "$YONDER_REPO_ROOT/app"
[[ -x node_modules/.bin/tauri ]] || yonder_die 'Run ./install-dev-deps.sh before building.'

# Reuse one Cargo target directory. Cargo separates build profiles and architectures.
export CARGO_TARGET_DIR="$PWD/src-tauri/target/macos-local/build"
export CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-1}"
mkdir -p "$CARGO_TARGET_DIR"
# Serialize Tauri bundling so concurrent invocations cannot overwrite the same app.
exec 9>>"$CARGO_TARGET_DIR/.yonder-build.lock"
/usr/bin/lockf 9
product_name=$(node -p 'require("./src-tauri/tauri.conf.json").productName')
printf 'Building %s for %s into %s\n' "$mode" "$YONDER_TARGET" "$CARGO_TARGET_DIR"

# Use only the repository's ad-hoc identity for dev, even in a signing-enabled shell.
unset APPLE_SIGNING_IDENTITY APPLE_CERTIFICATE APPLE_CERTIFICATE_PASSWORD
unset APPLE_ID APPLE_PASSWORD APPLE_TEAM_ID APPLE_API_KEY APPLE_API_ISSUER APPLE_API_KEY_PATH
unset TAURI_SIGNING_PRIVATE_KEY TAURI_SIGNING_PRIVATE_KEY_PASSWORD
npm run tauri -- build --target "$YONDER_TARGET" --bundles app --ci "${build_options[@]}" -- --locked

bundle="$CARGO_TARGET_DIR/$YONDER_TARGET/$profile/bundle/macos/$product_name.app"
[[ -d $bundle ]] || yonder_die 'The macOS bundle is missing.'
if [[ $mode == release && -d "$bundle/Contents/_CodeSignature" ]]; then
  yonder_die 'Release bundle was unexpectedly signed.'
fi
printf '%s App: %s\n' "$mode" "$bundle"
