#!/bin/bash
set -euo pipefail

source "$(dirname "${BASH_SOURCE[0]}")/install-dev-deps.sh"

usage='Usage: ./scripts/build-macos.sh [dev|release|dev-dmg|release-dmg]'

case $# in
  0)
    printf '%s\n' '请选择 Expanse 构建类型' \
      '  1) dev 开发版 App' \
      '  2) release 正式版 App（跳过 App 签名）' \
      '  3) dev 开发版 App + DMG' \
      '  4) release 正式版 App + DMG（跳过 App 签名）' \
      '  q) 退出'
    while true; do
      printf '请输入 [1/2/3/4/q]：'
      IFS= read -r choice || exit 1
      case $choice in
        1) mode=dev; break ;;
        2) mode=release; break ;;
        3) mode=dev-dmg; break ;;
        4) mode=release-dmg; break ;;
        q|Q) exit 0 ;;
        *) printf '%s\n' '请输入 1、2、3、4 或 q。' ;;
      esac
    done
    ;;
  1) mode=$1 ;;
  *) yonder_die "$usage" ;;
esac

app_mode=${mode%-dmg}
case $app_mode in
  dev)
    profile=debug
    build_options=(--debug)
    ;;
  release)
    profile=release
    # Preserve the Mach-O linker's signature while omitting bundle signing.
    build_options=(--no-sign --no-binary-patching)
    ;;
  *) yonder_die "$usage" ;;
esac

yonder_configure_toolchain check
cd "$YONDER_REPO_ROOT/app"
[[ -x node_modules/.bin/tauri ]] || yonder_die 'Run ./scripts/install-dev-deps.sh before building.'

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

bundle_dir="$CARGO_TARGET_DIR/$YONDER_TARGET/$profile/bundle"
bundle="$bundle_dir/macos/$product_name.app"
[[ -d $bundle ]] || yonder_die 'The macOS bundle is missing.'
if [[ $app_mode == release && -d "$bundle/Contents/_CodeSignature" ]]; then
  yonder_die 'Release bundle was unexpectedly signed.'
fi
printf '%s App: %s\n' "$app_mode" "$bundle"

if [[ $mode == *-dmg ]]; then
  (
    dmg_dir="$bundle_dir/dmg"
    mkdir -p "$dmg_dir"
    staging=$(mktemp -d "$dmg_dir/.yonder-dmg.XXXXXXXX")
    trap 'rm -rf "$staging"' EXIT
    mkdir "$staging/payload"
    /usr/bin/ditto "$bundle" "$staging/payload/$product_name.app"
    ln -s /Applications "$staging/payload/Applications"

    version=$(/usr/bin/plutil -extract CFBundleShortVersionString raw "$bundle/Contents/Info.plist")
    dmg="$dmg_dir/${product_name}_${version}_$(uname -m)_${app_mode}.dmg"
    /usr/bin/hdiutil create -srcfolder "$staging/payload" -fs HFS+ -format UDZO \
      -volname "$product_name $app_mode" "$staging/image.dmg"
    /usr/bin/hdiutil verify "$staging/image.dmg"
    mv -f "$staging/image.dmg" "$dmg"
    printf '%s DMG: %s\n' "$app_mode" "$dmg"
  )
fi
