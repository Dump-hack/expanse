#!/bin/bash
set -euo pipefail
umask 077

scripts_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
repo_root=${scripts_dir%/*}
source "$scripts_dir/sign-macos.sh"

usage='Usage: ./scripts/release-macos.sh --identity-dir ABS_PATH --keychain ABS_PATH --output ABS_NEW_DIR [--target aarch64-apple-darwin|x86_64-apple-darwin] [--version VERSION] [--app-only | --zip]'
targets=(aarch64-apple-darwin x86_64-apple-darwin)
target_override=''
version=''
identity_dir=''
keychain=''
output=''
zip=0
app_only=0
while [[ $# -gt 0 ]]; do
  if [[ $1 == --zip && $zip == 0 ]]; then
    zip=1
    shift
    continue
  fi
  if [[ $1 == --app-only && $app_only == 0 ]]; then
    app_only=1
    shift
    continue
  fi
  [[ $# -ge 2 && -n $2 ]] || release_die "$usage"
  case $1 in
    --version) [[ -z $version ]] || release_die "$usage"; version=$2 ;;
    --identity-dir) [[ -z $identity_dir ]] || release_die "$usage"; identity_dir=$2 ;;
    --keychain) [[ -z $keychain ]] || release_die "$usage"; keychain=$2 ;;
    --output) [[ -z $output ]] || release_die "$usage"; output=$2 ;;
    --target) [[ -z $target_override ]] || release_die "$usage"; target_override=$2 ;;
    *) release_die "$usage" ;;
  esac
  shift 2
done
case $target_override in
  '') ;;
  aarch64-apple-darwin|x86_64-apple-darwin) targets=("$target_override") ;;
  *) release_die "$usage" ;;
esac
[[ $app_only == 0 || $zip == 0 ]] || release_die "$usage"
[[ $identity_dir == /* && $keychain == /* && $output == /* ]] || release_die "$usage"
output_name=${output##*/}
[[ -n $output_name && $output_name != . && $output_name != .. && $output != *[[:cntrl:]]* ]] ||
  release_die 'Invalid output directory.'
output_parent=$(cd -- "${output%/*}/" && pwd -P)
output="${output_parent%/}/$output_name"
[[ ! -e $output && ! -L $output && -d ${output%/*}/ ]] ||
  release_die 'The output directory must be new, with an existing parent.'

cd -- "$repo_root"
source_status=$(git status --porcelain --untracked-files=all -- app scripts)
source_revision=$(git rev-parse --short HEAD)
printf 'Source revision: %s\n' "$source_revision" >&2
if [[ -n $source_status ]]; then
  printf '%s\n' 'Building with local changes under app/ or scripts/.' >&2
fi
config="$repo_root/app/src-tauri/tauri.conf.json"
configured_version=$(/usr/bin/plutil -extract version raw -o - -- "$repo_root/app/package.json")
configured_id=$(/usr/bin/plutil -extract identifier raw -o - -- "$config")
version=${version:-$configured_version}
[[ $version == "$configured_version" ]] || release_die "Requested version differs from the Tauri version: $configured_version"
release_identity_load "$identity_dir"
[[ $configured_id == "$RELEASE_BUNDLE_ID" ]] || release_die 'The approved signing identity belongs to a different Bundle ID.'

work=$(/usr/bin/mktemp -d /private/tmp/expanse-release.XXXXXXXX)
lock_on_exit=0
published_apps=0
cleanup() {
  local status=$?
  trap - EXIT
  if [[ $lock_on_exit == 1 ]] && ! /usr/bin/security lock-keychain "$keychain"; then
    printf 'Could not lock the dedicated release Keychain: %s\n' "$keychain" >&2
    if [[ $status == 0 ]]; then status=1; fi
  fi
  if [[ $published_apps == 1 && $status != 0 ]]; then
    /bin/rm -rf -- "$output/arm64" "$output/x86_64"
    /bin/rmdir -- "$output"
  fi
  /bin/rm -rf -- "$work"
  exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
release_check_keychain "$keychain" "$work"
keychain=$RELEASE_KEYCHAIN
if [[ $RELEASE_CERT_PROFILE == generated ]]; then
  lock_on_exit=1
fi

(
  source "$scripts_dir/install-dev-deps.sh"
  expanse_configure_toolchain check
  for target in "${targets[@]}"; do
    expanse_require_rust_target check "$target"
  done
  cd -- "$repo_root/app"
  python3 ../scripts/sync-app-version.py --check
  node --test src/js/*.test.mjs
  CARGO_TARGET_DIR="$repo_root/app/src-tauri/target/macos-local/build" \
    cargo test --locked --target "$EXPANSE_TARGET" --manifest-path src-tauri/Cargo.toml
) >&2

apps=()
for target in "${targets[@]}"; do
  stage="$work/$target"
  mkdir -- "$stage"
  result_file="$work/$target-app-path"
  if "$scripts_dir/build-app.sh" release --stage-dir "$stage" --target "$target" > "$result_file"; then
    IFS= read -r app < "$result_file" || release_die 'The build emitted no staged App path.'
  else
    build_status=$?
    printf 'Build for %s failed (exit %s).\n' "$target" "$build_status" >&2
    exit "$build_status"
  fi
  /usr/bin/cmp -s "$result_file" <(printf '%s\n' "$app") ||
    release_die 'The build emitted more than one result or an invalid path.'
  [[ $app == "$stage/"*.app && ${app%/*} == "$stage" && $app != *$'\r'* && -d $app && ! -L $app ]] ||
    release_die 'Unexpected staged App path.'
  [[ ! -e $app/Contents/_CodeSignature && ! -L $app/Contents/_CodeSignature ]] ||
    release_die 'The staged App already has a bundle signature.'
  plist="$app/Contents/Info.plist"
  [[ $(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$plist") == "$configured_id" ]] ||
    release_die 'Staged App identifier does not match the current build.'
  [[ $(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$plist") == "$version" ]] ||
    release_die 'Staged App version does not match the requested release.'
  apps+=("$app")
done

for app in "${apps[@]}"; do
  "$scripts_dir/sign-macos.sh" --identity-dir "$identity_dir" --keychain "$keychain" "$app" >&2
done
if [[ $lock_on_exit == 1 ]]; then
  /usr/bin/security lock-keychain "$keychain"
  lock_on_exit=0
fi
printf 'Verified build version %s for %s.\n' "$version" "$configured_id" >&2
if [[ $app_only == 1 ]]; then
  mkdir -- "$output"
  published_apps=1
  for app in "${apps[@]}"; do
    case ${app%/*} in
      */aarch64-apple-darwin) arch=arm64 ;;
      */x86_64-apple-darwin) arch=x86_64 ;;
    esac
    mkdir -- "$output/$arch"
    signed_app="$output/$arch/${app##*/}"
    /usr/bin/ditto "$app" "$signed_app"
    "$scripts_dir/verify-release-identity.sh" --identity-dir "$identity_dir" "$signed_app" >&2
    printf '%s\n' "$signed_app"
  done
  exit 0
fi
package_args=(--identity-dir "$identity_dir" --output "$output")
if [[ $zip == 1 ]]; then
  package_args+=(--zip)
fi
"$scripts_dir/package-macos.sh" "${package_args[@]}" "${apps[@]}"
