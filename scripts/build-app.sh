#!/bin/bash
set -euo pipefail

usage='Usage: ./scripts/build-app.sh [dev|release|dev-dmg|release-dmg]
       ./scripts/build-app.sh release --stage-dir ABSOLUTE_PATH [--target aarch64-apple-darwin|x86_64-apple-darwin]'
stage=''
target=''
if [[ $# -gt 1 ]]; then
  if [[ ( $# -ne 3 && $# -ne 5 ) || $1 != release || $2 != --stage-dir ]]; then
    printf '%s\n' "$usage" >&2
    exit 1
  fi
  if [[ $# -eq 5 ]]; then
    if [[ $4 != --target || -z $5 ]]; then
      printf '%s\n' "$usage" >&2
      exit 1
    fi
    target=$5
  fi
  # Only the final, validated path goes to the caller's stdout.
  exec 3>&1 1>&2
fi

source "$(dirname "${BASH_SOURCE[0]}")/install-dev-deps.sh" 3>&-

check_stage() {
  local entries
  [[ -d $stage && ! -L $stage && $(cd -- "$stage" && pwd -P) == "$stage" &&
     $(/usr/bin/stat -f '%u:%Lp:%d:%i' "$stage") == "$stage_identity" ]] ||
    expanse_die 'Release staging directory changed.'
  entries=$(/usr/bin/find "$stage" -mindepth 1 -maxdepth 1 -print -quit)
  [[ -z $entries ]] || expanse_die 'Release staging directory must be empty.'
}

check_build_dirs() {
  local dir
  for dir; do
    [[ ! -L $dir && ( ! -e $dir || -d $dir ) ]] ||
      expanse_die "Invalid build directory: $dir"
  done
}

check_release_bundle() {
  local app=$1 plist executable
  plist="$app/Contents/Info.plist"
  [[ -d $app && ! -L $app && ! -L $app/Contents && -f $plist && ! -L $plist &&
     ! -e $app/Contents/_CodeSignature && ! -L $app/Contents/_CodeSignature ]] ||
    expanse_die "Invalid unsigned App bundle: $app"
  [[ $(/usr/bin/plutil -extract CFBundleIdentifier raw "$plist") == "$bundle_identifier" &&
     $(/usr/bin/plutil -extract CFBundleShortVersionString raw "$plist") == "$bundle_version" &&
     $(/usr/bin/plutil -extract CFBundleVersion raw "$plist") == "$build_version" ]] ||
    expanse_die "Unexpected bundle identity or version: $app"
  executable=$(/usr/bin/plutil -extract CFBundleExecutable raw "$plist")
  [[ -n $executable && $executable != */* && $executable != . && $executable != .. &&
     $executable != *$'\n'* && $executable != *$'\r'* ]] ||
    expanse_die "Invalid CFBundleExecutable: $app"
  executable="$app/Contents/MacOS/$executable"
  [[ ! -L $app/Contents/MacOS && -f $executable && ! -L $executable && -x $executable &&
     $(/usr/bin/lipo -archs "$executable") == "$target_arch" ]] ||
    expanse_die "Invalid main executable or architecture: $app"
}

# Keep the entire interactive prompt, including validation feedback, in English.
expanse_menu_die() {
  printf '%s\n' "$*" >&2
  exit 1
}

interactive_release() (
  local action=$1 target app output identity_dir keychain default_output
  local release_script="$EXPANSE_REPO_ROOT/scripts/release-macos.sh"
  local package_script="$EXPANSE_REPO_ROOT/scripts/package-macos.sh"
  local -a build_args apps
  source "$EXPANSE_REPO_ROOT/scripts/macos-signing-common.sh"
  source "$EXPANSE_REPO_ROOT/scripts/macos-signing-menu.sh"

  if [[ $action == package ]]; then
    printf '%s' 'Absolute path to the signed .app bundle: '
    IFS= read -r app || exit 1
    [[ $app == /*.app ]] || expanse_menu_die 'Enter an absolute path ending in .app.'
  else
    printf '%s' 'Target architecture (arm64, x86_64, or both) [current Mac]: '
    IFS= read -r target || exit 1
    case ${target:-$(uname -m)} in
      arm64) build_args=(--target aarch64-apple-darwin) ;;
      x86_64) build_args=(--target x86_64-apple-darwin) ;;
      both) build_args=() ;;
      *) expanse_menu_die 'Enter arm64, x86_64, or both.' ;;
    esac
  fi

  default_output="$EXPANSE_REPO_ROOT/dist/expanse-$action-$(date +%Y%m%d-%H%M%S)"
  printf 'Absolute path to a new output directory [%s]: ' "$default_output"
  IFS= read -r output || exit 1
  if [[ -z $output ]]; then
    mkdir -p -- "$EXPANSE_REPO_ROOT/dist"
    output=$default_output
  fi
  [[ $output == /* && ${output##*/} != '' && ${output##*/} != . && ${output##*/} != .. &&
     $output != *[[:cntrl:]]* ]] || expanse_menu_die 'Enter a valid absolute path for the new output directory.'
  [[ ! -e $output && ! -L $output && -d ${output%/*}/ ]] || expanse_menu_die 'The output directory must not already exist. Its parent directory must exist.'
  load_macos_signing_choice "${EXPANSE_SIGNING_CONFIG:-$HOME/.config/expanse/macos-signing.json}" \
    "$action" "$EXPANSE_REPO_ROOT"

  case $action in
    package) "$package_script" --identity-dir "$identity_dir" --output "$output" "$app" ;;
    signed-app)
      "$release_script" --app-only --identity-dir "$identity_dir" --keychain "$keychain" \
        --output "$output" "${build_args[@]+${build_args[@]}}"
      ;;
    signed-app-dmg)
      mkdir -- "$output"
      if ! "$release_script" --app-only --identity-dir "$identity_dir" --keychain "$keychain" \
          --output "$output/apps" "${build_args[@]+${build_args[@]}}"; then
        rmdir -- "$output"
        exit 1
      fi
      shopt -s nullglob
      apps=("$output"/apps/*/*.app)
      "$package_script" --identity-dir "$identity_dir" --output "$output/dmg" "${apps[@]}"
      ;;
  esac
)

case $# in
  0)
    printf '%s\n' 'Choose an Expanse build option' \
      '   1) Build the macOS development app' \
      '   2) Build and sign the macOS release app' \
      '   3) Build the macOS development app and create a DMG' \
      '   4) Create a DMG from an existing signed macOS app' \
      '   5) Build and sign the macOS release app and create a DMG' \
      '   6) Windows release installer (.exe) - x64' \
      '   7) Windows release installer (.exe) - ARM64' \
      '   8) Windows release installers (.exe) - x64 and ARM64' \
      '   9) Windows development installer (.exe) - x64' \
      '  10) Windows development installer (.exe) - ARM64' \
      '  11) Windows development installers (.exe) - x64 and ARM64' \
      '   q) Quit'
    while true; do
      printf 'Enter 1-11 or q: '
      IFS= read -r choice || exit 1
      case $choice in
        1) mode=dev; break ;;
        2) interactive_release signed-app; exit ;;
        3) mode=dev-dmg; break ;;
        4) interactive_release package; exit ;;
        5) interactive_release signed-app-dmg; exit ;;
        6|7|8|9|10|11)
          case $choice in
            6|9) windows_arch=x64 ;;
            7|10) windows_arch=arm64 ;;
            8|11) windows_arch=both ;;
          esac
          windows_mode=release
          if (( choice >= 9 )); then
            windows_mode=dev
          fi
          exec /bin/bash "$EXPANSE_REPO_ROOT/scripts/build-windows-cross.sh" "$windows_arch" "$windows_mode"
          ;;
        q|Q) exit 0 ;;
        *) printf '%s\n' 'Invalid option. Please try again.' ;;
      esac
    done
    ;;
  1) mode=$1 ;;
  3|5)
    mode=release
    stage=$3
    while [[ $stage == */ && $stage != / ]]; do stage=${stage%/}; done
    [[ $stage == /* && $stage != / && $stage != */. && $stage != */.. &&
       $stage != *$'\n'* && $stage != *$'\r'* && -d $stage && ! -L $stage ]] ||
      expanse_die 'Expected an absolute release staging directory without symlinks or line breaks.'
    stage=$(cd -- "$stage" && pwd -P)
    [[ $stage != / && $stage != *$'\n'* && $stage != *$'\r'* ]] ||
      expanse_die 'Invalid release staging path.'
    stage_identity=$(/usr/bin/stat -f '%u:%Lp:%d:%i' "$stage")
    [[ $stage_identity == "$EUID:700:"* ]] ||
      expanse_die 'Release staging requires a directory owned by the caller with mode 0700.'
    check_stage
    ;;
  *) expanse_die "$usage" ;;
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
  *) expanse_die "$usage" ;;
esac

expanse_configure_toolchain check "$target" 3>&-
cd "$EXPANSE_REPO_ROOT/app"
[[ -x node_modules/.bin/tauri ]] || expanse_die 'Run ./scripts/install-dev-deps.sh before building.'
python3 ../scripts/sync-app-version.py --check

# Reuse one Cargo target directory. Cargo separates build profiles and architectures.
export CARGO_TARGET_DIR="$PWD/src-tauri/target/macos-local/build"
export CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-1}"
if [[ -n $stage ]]; then
  repo_root=$(cd -- "$EXPANSE_REPO_ROOT" && pwd -P)
  [[ $(pwd -P) == "$repo_root/app" ]] || expanse_die 'The app directory must not be a symlink.'
  CARGO_TARGET_DIR="$repo_root/app/src-tauri/target/macos-local/build"
  build_dirs=("$repo_root/app/src-tauri" "$repo_root/app/src-tauri/target"
    "$repo_root/app/src-tauri/target/macos-local" "$CARGO_TARGET_DIR")
  check_build_dirs "${build_dirs[@]}"
  case "$stage" in "$CARGO_TARGET_DIR"|"$CARGO_TARGET_DIR/"*) expanse_die 'Staging overlaps Cargo output.' ;; esac
  case "$CARGO_TARGET_DIR" in "$stage/"*) expanse_die 'Staging contains Cargo output.' ;; esac
fi
mkdir -p "$CARGO_TARGET_DIR"
# Serialize Tauri bundling so concurrent invocations cannot overwrite the same app.
lock_file="$CARGO_TARGET_DIR/.expanse-build.lock"
[[ ! -L $lock_file && ( ! -e $lock_file || -f $lock_file ) ]] ||
  expanse_die "Invalid build lock: $lock_file"
exec 9>>"$lock_file"
/usr/bin/lockf 9

target_dir="$CARGO_TARGET_DIR/$EXPANSE_TARGET"
bundle_dir="$target_dir/$profile/bundle"
if [[ -n $stage ]]; then
  config_fields=$(node -e '
    const config = require("./src-tauri/tauri.conf.json");
    const version = require("./package.json").version;
    const fields = [
      config.productName,
      config.identifier,
      version,
      config.bundle?.macOS?.bundleVersion ?? version,
    ];
    if (fields.some(field => typeof field !== "string" || !field || /[\/\r\n\0]/.test(field)) ||
        [".", ".."].includes(config.productName)) {
      throw new Error("Invalid product name, bundle identifier, or version in Tauri config.");
    }
    process.stdout.write(fields.join("\n"));
  ')
  {
    IFS= read -r product_name
    IFS= read -r bundle_identifier
    IFS= read -r bundle_version
    IFS= read -r build_version
  } <<< "$config_fields"
  case $EXPANSE_TARGET in
    aarch64-apple-darwin) target_arch=arm64 ;;
    x86_64-apple-darwin) target_arch=x86_64 ;;
    *) expanse_die "Unsupported macOS build target: $EXPANSE_TARGET" ;;
  esac
  build_dirs+=("$target_dir" "$target_dir/$profile" "$bundle_dir" "$bundle_dir/macos")
  check_build_dirs "${build_dirs[@]}"
  check_stage
else
  product_name=$(node -p 'require("./src-tauri/tauri.conf.json").productName')
fi
bundle="$bundle_dir/macos/$product_name.app"

if [[ -n $stage && ( -e $bundle || -L $bundle ) ]]; then
  old_plist="$bundle/Contents/Info.plist"
  [[ -d $bundle && ! -L $bundle && ! -L $bundle/Contents &&
     -f $old_plist && ! -L $old_plist ]] ||
    expanse_die "Cannot safely replace the previous bundle: $bundle"
  old_bundle_identifier=$(/usr/bin/plutil -extract CFBundleIdentifier raw "$old_plist") ||
    expanse_die "Cannot safely replace the previous bundle: $bundle"
  # The first build after the Bundle ID change may still have Expanse's old bundle in the cache.
  [[ $old_bundle_identifier == "$bundle_identifier" ||
     ( $bundle_identifier == com.expanse && $old_bundle_identifier == io.github.dump-hack.yonder-lan-sync ) ]] ||
    expanse_die "Cannot safely replace the previous bundle: $bundle"
  # A successful invocation must produce a new bundle, not reuse a stale bundle.
  rm -rf -- "$bundle"
fi
expanse_build_log build "macOS $mode ($EXPANSE_TARGET) → $CARGO_TARGET_DIR"

# Use only the repository's ad-hoc identity for dev, even in a signing-enabled shell.
unset APPLE_SIGNING_IDENTITY APPLE_CERTIFICATE APPLE_CERTIFICATE_PASSWORD
unset APPLE_ID APPLE_PASSWORD APPLE_TEAM_ID APPLE_API_KEY APPLE_API_ISSUER APPLE_API_KEY_PATH
unset TAURI_SIGNING_PRIVATE_KEY TAURI_SIGNING_PRIVATE_KEY_PASSWORD
npm run tauri -- build --target "$EXPANSE_TARGET" --bundles app --ci "${build_options[@]}" -- --locked 3>&- || {
  status=$?
  expanse_build_log failed "$EXPANSE_TARGET ($status)" >&2
  exit "$status"
}

if [[ -n $stage ]]; then
  check_build_dirs "${build_dirs[@]}"
  check_release_bundle "$bundle"
  check_stage
  staged_app="$stage/$product_name.app"
  /usr/bin/ditto "$bundle" "$staged_app" 3>&-
  check_release_bundle "$staged_app"
  printf '%s\n' "$staged_app" >&3
  exit 0
fi

[[ -d $bundle ]] || expanse_die 'The macOS bundle is missing.'
if [[ $app_mode == release && -d "$bundle/Contents/_CodeSignature" ]]; then
  expanse_die 'Release bundle was unexpectedly signed.'
fi
expanse_build_log app "$app_mode → $bundle"

if [[ $mode == *-dmg ]]; then
  (
    source "$EXPANSE_REPO_ROOT/scripts/macos-dmg.sh"
    if [[ $mode == release-dmg ]]; then
      expanse_build_log unsigned 'release-dmg' >&2
    fi
    dmg_dir="$bundle_dir/dmg"
    mkdir -p "$dmg_dir"
    staging=$(mktemp -d "$dmg_dir/.expanse-dmg.XXXXXXXX")
    trap 'rm -rf "$staging"' EXIT
    version=$(/usr/bin/plutil -extract CFBundleShortVersionString raw "$bundle/Contents/Info.plist")
    dmg="$dmg_dir/${product_name}_${version}_$(uname -m)_${app_mode}.dmg"
    create_macos_dmg "$bundle" "$product_name $app_mode" "$staging/image.dmg"
    mv -f "$staging/image.dmg" "$dmg"
    expanse_build_log dmg "$app_mode → $dmg"
  )
fi
