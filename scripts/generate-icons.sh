#!/bin/bash
set -euo pipefail

if [[ $# != 0 ]]; then
  printf '%s\n' 'Usage: ./scripts/generate-icons.sh' >&2
  exit 2
fi

scripts_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
app_dir="${scripts_dir%/*}/app"
icons_dir="$app_dir/src-tauri/icons"

if ! command -v npm >/dev/null && [[ $(uname -s) == Darwin ]]; then
  source "$scripts_dir/install-dev-deps.sh"
  expanse_configure_toolchain check
fi
if ! command -v npm >/dev/null || [[ ! -x $app_dir/node_modules/.bin/tauri ]]; then
  printf '%s\n' 'Install Node.js and the app dependencies before generating icons.' >&2
  exit 1
fi

# Tauri also generates mobile assets. Stage its output and refresh the desktop set.
mkdir -p -- "$app_dir/src-tauri/target"
staging=$(mktemp -d "$app_dir/src-tauri/target/.generate-icons.XXXXXXXX")
trap 'rm -rf -- "$staging"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
npm --prefix "$app_dir" run icons -- --output "$staging"

desktop_icons=(
  32x32.png 64x64.png 128x128.png 128x128@2x.png
  icon.png icon.icns icon.ico StoreLogo.png
  Square30x30Logo.png Square44x44Logo.png Square71x71Logo.png Square89x89Logo.png
  Square107x107Logo.png Square142x142Logo.png Square150x150Logo.png
  Square284x284Logo.png Square310x310Logo.png
)
for icon in "${desktop_icons[@]}"; do
  if [[ ! -s $staging/$icon ]]; then
    printf 'Tauri did not generate %s.\n' "$icon" >&2
    exit 1
  fi
  if [[ -L $icons_dir/$icon || ( -e $icons_dir/$icon && ! -f $icons_dir/$icon ) ]]; then
    printf 'Invalid desktop icon destination: %s\n' "$icons_dir/$icon" >&2
    exit 1
  fi
done

mkdir -p -- "$icons_dir"
for icon in "${desktop_icons[@]}"; do
  mv -f -- "$staging/$icon" "$icons_dir/$icon"
done
printf 'Generated %s desktop icons in %s\n' "${#desktop_icons[@]}" "$icons_dir"
