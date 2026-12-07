#!/bin/bash

# Shared by the local build and signed release packager.
create_macos_dmg() (
  local app=$1 volume_name=$2 image=$3 work
  [[ -d $app && ! -L $app && $app == *.app && $image == *.dmg &&
     ! -e $image && ! -L $image ]] || {
    printf '%s\n' 'DMG creation requires an App directory and a new .dmg path.' >&2
    return 1
  }

  work=$(mktemp -d "$(dirname -- "$image")/.dmg-payload.XXXXXXXX") || return
  trap 'rm -rf -- "$work"' EXIT
  mkdir "$work/payload" || return
  /usr/bin/ditto "$app" "$work/payload/${app##*/}" || return
  ln -s /Applications "$work/payload/Applications" || return
  /usr/bin/hdiutil create -srcfolder "$work/payload" -fs HFS+ -format UDZO \
    -volname "$volume_name" "$image" || return
  /usr/bin/hdiutil verify "$image"
)
