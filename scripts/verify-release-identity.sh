#!/bin/bash
set -euo pipefail

source "$(dirname "${BASH_SOURCE[0]}")/macos-signing-common.sh"

release_inspect_app() {
  local app=$1 work=$2 plist executable bundle_id version_key version path relative format

  [[ $app == /*.app && $app != *$'\n'* && $app != *$'\r'* &&
     -d $app && ! -L $app ]] || release_die 'Expected an absolute path to an App bundle.'
  plist="$app/Contents/Info.plist"
  [[ -f $plist && ! -L $plist && ! -L "$app/Contents" ]] \
    || release_die 'App Info.plist is missing or is not a regular bundle file.'
  /usr/bin/plutil -lint "$plist" >/dev/null
  [[ $(/usr/libexec/PlistBuddy -c 'Print :CFBundlePackageType' "$plist") == APPL ]] \
    || release_die 'Unexpected CFBundlePackageType in App Info.plist.'
  bundle_id=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$plist")
  [[ $bundle_id == "$RELEASE_BUNDLE_ID" ]] || release_die "Unexpected App Bundle ID: $bundle_id"
  for version_key in CFBundleShortVersionString CFBundleVersion; do
    version=$(/usr/libexec/PlistBuddy -c "Print :$version_key" "$plist")
    [[ -n $version && $version != *$'\n'* && $version != *$'\r'* ]] \
      || release_die "Invalid $version_key in App Info.plist."
  done
  executable=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$plist")
  [[ -n $executable && $executable != . && $executable != .. && $executable != */* &&
     $executable != *$'\n'* && $executable != *$'\r'* ]] || release_die 'Invalid CFBundleExecutable.'
  RELEASE_APP_EXECUTABLE="$app/Contents/MacOS/$executable"
  [[ ! -L "$app/Contents/MacOS" && -f $RELEASE_APP_EXECUTABLE &&
     ! -L $RELEASE_APP_EXECUTABLE && -x $RELEASE_APP_EXECUTABLE ]] \
    || release_die 'App main executable is missing or is not a regular executable.'
  format=$(LC_ALL=C /usr/bin/file -b "$RELEASE_APP_EXECUTABLE")
  [[ $format == *Mach-O*executable* ]] || release_die 'The App main executable must be Mach-O.'
  RELEASE_APP_ARCHS=$(/usr/bin/lipo -archs "$RELEASE_APP_EXECUTABLE")
  case $RELEASE_APP_ARCHS in
    arm64|x86_64|'arm64 x86_64'|'x86_64 arm64') ;;
    *) release_die "Unsupported App architecture: $RELEASE_APP_ARCHS" ;;
  esac

  # The audited Tauri bundle has one Mach-O, no sidecars, and no nested code.
  # Reject topology changes until each new target has reviewed signing options.
  /usr/bin/find "$app" -mindepth 1 -print0 >"$work/bundle-entries"
  while IFS= read -r -d '' path; do
    relative=${path#"$app/"}
    [[ ! -L $path && ( -d $path || -f $path ) ]] \
      || release_die "Unsupported App bundle entry: $relative"
    case $relative in
      Contents|Contents/MacOS|Contents/Resources|Contents/_CodeSignature)
        [[ -d $path ]] || release_die "Expected a directory in App bundle: $relative"
        ;;
      "Contents/MacOS/$executable"|Contents/Info.plist|Contents/PkgInfo|Contents/_CodeSignature/CodeResources)
        [[ -f $path ]] || release_die "Expected a file in App bundle: $relative"
        ;;
      Contents/Resources/*)
        case $relative in
          *.app|*.framework|*.bundle|*.plugin|*.appex|*.xpc|*.dylib|*.so|*.systemextension)
            release_die "App contains an unreviewed signing target: $relative"
            ;;
        esac
        if [[ -f $path ]]; then
          format=$(LC_ALL=C /usr/bin/file -b "$path")
          [[ $format != *Mach-O* && ! -x $path ]] \
            || release_die "App contains unreviewed executable code: $relative"
        fi
        ;;
      *) release_die "App contains an unreviewed bundle entry: $relative" ;;
    esac
  done <"$work/bundle-entries"
}

release_verify_app_signature() {
  local app=$1 work=$2 requirement architecture actual_requirement actual_sha256 details
  requirement=$(release_identity_requirement)
  /usr/bin/codesign --verify --deep --strict --all-architectures "-R=$requirement" "$app"
  /usr/bin/csreq -r "=$requirement" -b "$work/expected-requirement"
  for architecture in $RELEASE_APP_ARCHS; do
    # A universal App can carry a different signature on each Mach-O slice.
    /usr/bin/codesign --display --arch "$architecture" -r- "$app" >"$work/requirements"
    actual_requirement=$(/usr/bin/sed -n 's/^designated => //p' "$work/requirements")
    [[ -n $actual_requirement && $actual_requirement != *$'\n'* ]] \
      || release_die "Missing or ambiguous designated requirement ($architecture)."
    /usr/bin/csreq -r "=$actual_requirement" -b "$work/actual-requirement-$architecture"
    /usr/bin/cmp -s "$work/expected-requirement" "$work/actual-requirement-$architecture" \
      || release_die "Embedded designated requirement does not match the pinned requirement ($architecture)."

    /usr/bin/codesign --display --arch "$architecture" \
      --extract-certificates="$work/cert-$architecture-" "$app"
    [[ -s "$work/cert-$architecture-0" ]] || release_die "Leaf certificate is missing ($architecture)."
    actual_sha256=$(release_digest 256 <"$work/cert-$architecture-0")
    [[ $actual_sha256 == "$RELEASE_CERT_SHA256" ]] || release_die "Leaf certificate SHA-256 mismatch ($architecture)."

    /usr/bin/codesign --display --arch "$architecture" --entitlements - --xml "$app" >"$work/entitlements"
    [[ ! -s "$work/entitlements" ]] || release_die "App has unreviewed signing entitlements ($architecture)."
    details=$(LC_ALL=C /usr/bin/codesign --display --arch "$architecture" --verbose=4 "$app" 2>&1)
    [[ $details =~ flags=0x([[:xdigit:]]+) ]] && (( (16#${BASH_REMATCH[1]} & 0x10000) != 0 )) \
      || release_die "Hardened Runtime is missing ($architecture)."
  done
  printf 'Verified release identity %s (%s), leaf SHA-256 %s\n' \
    "$RELEASE_BUNDLE_ID" "$RELEASE_APP_ARCHS" "$RELEASE_CERT_SHA256"
}

if [[ ${BASH_SOURCE[0]} == "$0" ]]; then
  [[ $# -eq 3 && $1 == --identity-dir ]] \
    || release_die 'Usage: verify-release-identity.sh --identity-dir DIR /path/to/Expanse.app'
  umask 077
  verification_work=$(mktemp -d)
  trap 'rm -rf -- "$verification_work"' EXIT
  release_identity_load "$2"
  release_inspect_app "$3" "$verification_work"
  release_verify_app_signature "$3" "$verification_work"
fi
