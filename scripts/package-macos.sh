#!/bin/bash
set -euo pipefail
umask 077

scripts_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
source "$scripts_dir/macos-signing-common.sh"
source "$scripts_dir/macos-dmg.sh"

usage='Usage: ./scripts/package-macos.sh --identity-dir ABS_PATH --output ABS_NEW_DIR [--zip] ABS_SIGNED_APP [ABS_SIGNED_APP]'
identity_dir=''
output=''
zip=0
while [[ $# -gt 0 && $1 == --* ]]; do
  case $1 in
    --identity-dir) [[ -z $identity_dir && -n ${2:-} ]] || release_die "$usage"; identity_dir=$2; shift 2 ;;
    --output) [[ -z $output && -n ${2:-} ]] || release_die "$usage"; output=$2; shift 2 ;;
    --zip) [[ $zip == 0 ]] || release_die "$usage"; zip=1; shift ;;
    *) release_die "$usage" ;;
  esac
done
[[ $# -ge 1 && $# -le 2 && $identity_dir == /* && $output == /* ]] || release_die "$usage"
app_count=$#
output_name=${output##*/}
[[ -n $output_name && $output_name != . && $output_name != .. && $output != *$'\n'* && $output != *$'\r'* ]] ||
  release_die 'Invalid output directory.'
output_parent=$(cd -- "${output%/*}/" && pwd -P)
output="${output_parent%/}/$output_name"
[[ ! -e $output && ! -L $output ]] || release_die "Release output already exists: $output"

work=$(/usr/bin/mktemp -d "$output_parent/.expanse-package.XXXXXXXX")
mountpoint="$work/mount"
assets=()
first_release=''
first_arch=''
claimed_output=0
completed=0
cleanup() {
  local status=$?
  trap - EXIT
  if [[ -d $mountpoint && $(/usr/bin/stat -f %d "$mountpoint") != "$work_device" ]] &&
     ! /usr/bin/hdiutil detach "$mountpoint" >&2; then
    printf 'Could not detach the release image. Temporary directory retained at %s\n' "$work" >&2
    if [[ $status == 0 ]]; then status=1; fi
  else
    /bin/rm -rf -- "$work"
  fi
  if [[ $claimed_output == 1 && $completed == 0 ]]; then
    local asset
    for asset in "${assets[@]}" SHA256SUMS.txt; do
      /bin/rm -f -- "$output/$asset"
    done
    /bin/rmdir -- "$output"
  fi
  exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
work_device=$(/usr/bin/stat -f %d "$work")

verify_copy() {
  local app=$1 copy=$2 executable=$3
  "$scripts_dir/verify-release-identity.sh" --identity-dir "$identity_dir" "$copy" >&2
  /usr/bin/cmp "$app/Contents/Info.plist" "$copy/Contents/Info.plist"
  /usr/bin/cmp "$app/Contents/MacOS/$executable" "$copy/Contents/MacOS/$executable"
  /usr/bin/cmp "$app/Contents/_CodeSignature/CodeResources" "$copy/Contents/_CodeSignature/CodeResources"
}

package_app() {
  local app=$1 product_name plist version executable architectures arch_label asset_base dmg zip_file unpacked
  [[ $app == /*.app ]] || release_die "$usage"
  "$scripts_dir/verify-release-identity.sh" --identity-dir "$identity_dir" "$app" >&2
  product_name=${app##*/}
  product_name=${product_name%.app}
  [[ -n $product_name && $product_name != [-.]* && $product_name != *[[:cntrl:]]* && $product_name != *\\* ]] ||
    release_die 'Invalid App name for release assets.'
  plist="$app/Contents/Info.plist"
  version=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$plist")
  [[ $version =~ ^[0-9]+([.][0-9]+){2}(-[A-Za-z0-9-]+([.][A-Za-z0-9-]+)*)?([+][A-Za-z0-9-]+([.][A-Za-z0-9-]+)*)?$ ]] ||
    release_die 'Invalid bundle version for release assets.'
  executable=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$plist")
  architectures=$(/usr/bin/lipo -archs "$app/Contents/MacOS/$executable")
  case $architectures in
    arm64|x86_64) arch_label=$architectures ;;
    'x86_64 arm64'|'arm64 x86_64') arch_label=universal ;;
    *) release_die "Unsupported release architectures: $architectures" ;;
  esac
  if [[ $app_count == 2 ]]; then
    [[ $arch_label != universal && $arch_label != "$first_arch" ]] ||
      release_die 'A two-App release requires one arm64 App and one x86_64 App.'
    [[ -z $first_release || $first_release == "$product_name/$version" ]] ||
      release_die 'Both architectures must have the same App name and release version.'
    first_release="$product_name/$version"
    first_arch=$arch_label
  fi
  asset_base="${product_name}_${version}_${arch_label}_release"
  dmg="$asset_base.dmg"

  create_macos_dmg "$app" "$product_name release" "$work/$dmg" >&2
  mkdir -p -- "$mountpoint"
  /usr/bin/hdiutil attach -readonly -nobrowse -mountpoint "$mountpoint" "$work/$dmg" >&2
  [[ $(/usr/bin/readlink "$mountpoint/Applications") == /Applications ]] ||
    release_die 'Disk image is missing its Applications link.'
  verify_copy "$app" "$mountpoint/$product_name.app" "$executable"
  /usr/bin/hdiutil detach "$mountpoint" >&2
  assets+=("$dmg")

  if [[ $zip == 1 ]]; then
    zip_file="$asset_base.zip"
    unpacked="$work/unpacked-$arch_label"
    /usr/bin/ditto -c -k --sequesterRsrc --keepParent "$app" "$work/$zip_file"
    /usr/bin/ditto -x -k "$work/$zip_file" "$unpacked"
    verify_copy "$app" "$unpacked/$product_name.app" "$executable"
    assets+=("$zip_file")
  fi
}

for app; do
  package_app "$app"
done
(
  cd -- "$work"
  /usr/bin/shasum -a 256 "${assets[@]}" > SHA256SUMS.txt
  /usr/bin/shasum -a 256 -c SHA256SUMS.txt >&2
)

# Claim the directory only after both the packages and the manifest have passed.
# mkdir makes concurrent attempts at the same output mutually exclusive.
mkdir -- "$output"
claimed_output=1
for asset in "${assets[@]}" SHA256SUMS.txt; do
  /bin/ln -- "$work/$asset" "$output/$asset"
done
completed=1
expanse_build_log dmg "$output" >&2
printf '%s\n' "$output"
