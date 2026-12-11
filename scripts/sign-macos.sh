#!/bin/bash
set -euo pipefail

source "$(dirname "${BASH_SOURCE[0]}")/verify-release-identity.sh"

release_check_keychain() {
  local candidate=$1 work=$2 scripts_dir
  scripts_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
  RELEASE_KEYCHAIN=$(release_canonical_path "$candidate") || exit 1
  [[ -f $RELEASE_KEYCHAIN && ! -L $RELEASE_KEYCHAIN ]] ||
    release_die 'Expected an existing signing Keychain.'
  if [[ $RELEASE_CERT_PROFILE == system-keychain ]]; then
    [[ $RELEASE_KEYCHAIN == "$RELEASE_SYSTEM_KEYCHAIN" ]] ||
      release_die 'The selected certificate was pinned from the System Keychain. Use that Keychain for signing.'
  elif [[ $RELEASE_CERT_PROFILE != keychain ]]; then
    release_require_dedicated_keychain "$RELEASE_KEYCHAIN" "${scripts_dir%/*}"
  fi

  # Verify the pinned key pair and the local Code Signing trust policy separately.
  /usr/bin/security find-identity -p codesigning "$RELEASE_KEYCHAIN" >"$work/keychain-identities" \
    || release_die 'Unable to search the selected Keychain for signing identities.'
  /usr/bin/awk -v pin="$RELEASE_CERT_SHA1" 'toupper($2) == pin { found = 1 } END { exit !found }' \
    "$work/keychain-identities" || release_die 'The pinned signing key is not available in the supplied keychain.'
  /usr/bin/security find-certificate -a -Z "$RELEASE_KEYCHAIN" >"$work/keychain-certificates" \
    || release_die 'Unable to search the selected Keychain for certificates.'
  /usr/bin/awk -v pin="$RELEASE_CERT_SHA256" '$1 == "SHA-256" && toupper($3) == pin { found = 1 }
    END { exit !found }' "$work/keychain-certificates" \
    || release_die 'The pinned leaf certificate is not available in the supplied keychain.'
  /usr/bin/security find-identity -v -p codesigning "$RELEASE_KEYCHAIN" >"$work/valid-identities" \
    || release_die 'Unable to check Code Signing trust for the selected Keychain.'
  /usr/bin/awk -v pin="$RELEASE_CERT_SHA1" 'toupper($2) == pin { found = 1 } END { exit !found }' \
    "$work/valid-identities" \
    || release_die 'macOS does not accept the pinned identity under the local Code Signing trust policy.'
}

release_sign_main() (
  [[ $# -eq 5 && $1 == --identity-dir && $3 == --keychain ]] \
    || release_die 'Usage: sign-macos.sh --identity-dir DIR --keychain KEYCHAIN /path/to/staged/Expanse.app'

  scripts_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
  app=$5
  [[ $app == /*.app && $app != *$'\n'* && $app != *$'\r'* ]] \
    || release_die 'Expected an absolute path to a staged App.'
  stage=${app%/*}
  repo_dir=${scripts_dir%/*}
  release_require_private_directory "$stage"
  [[ $stage == "$(cd "$stage" && pwd -P)" ]] || release_die 'The signing staging directory must be a physical path.'
  release_require_repo_external "$stage" "$repo_dir"
  [[ ! -e "$app/Contents/_CodeSignature" && ! -L "$app/Contents/_CodeSignature" ]] \
    || release_die 'Signing requires a fresh staged App without a bundle signature.'

  # These are the signing options for the current audited Tauri target. Block a
  # changed config rather than silently discarding new entitlements or runtimes.
  tauri_dir="$repo_dir/app/src-tauri"
  config="$tauri_dir/tauri.conf.json"
  macos_override="$tauri_dir/tauri.macos.conf.json"
  [[ ! -e "$tauri_dir/tauri.macos.conf.json5" && ! -e "$tauri_dir/Tauri.macos.toml" ]] ||
    release_die 'Review the macOS override before signing.'
  if [[ -e $macos_override || -L $macos_override ]]; then
    [[ ! -L $macos_override && $(/usr/bin/plutil -convert json -o - -- "$macos_override") == '{"mainBinaryName":"Expanse"}' ]] ||
      release_die 'Review changes beyond the macOS executable name before signing.'
  fi
  [[ $(/usr/bin/plutil -type bundle.macOS "$config") == dictionary ]] \
    || release_die 'Unable to read the bundle.macOS configuration.'
  for setting in bundle.macOS.entitlements bundle.externalBin bundle.macOS.frameworks; do
    if /usr/bin/plutil -type "$setting" "$config" >/dev/null 2>&1; then
      release_die "Review the configured $setting before signing."
    fi
  done
  if /usr/bin/plutil -type bundle.macOS.hardenedRuntime "$config" >/dev/null 2>&1; then
    [[ $(/usr/bin/plutil -extract bundle.macOS.hardenedRuntime raw -expect bool -o - "$config") == true ]] \
      || release_die 'Review the changed Hardened Runtime setting before signing.'
  fi

  umask 077
  work=$(mktemp -d)
  trap 'rm -rf -- "$work"' EXIT
  release_identity_load "$2"
  release_inspect_app "$app" "$work"
  [[ $(/usr/bin/stat -f '%l' "$RELEASE_APP_EXECUTABLE") == 1 ]] \
    || release_die 'The staged executable must not be hard-linked.'
  release_check_keychain "$4" "$work"

  requirement=$(release_identity_requirement)
  /usr/bin/codesign --force --sign "$RELEASE_CERT_SHA1" --keychain "$RELEASE_KEYCHAIN" \
    --timestamp=none --options runtime --identifier "$RELEASE_BUNDLE_ID" \
    --requirements "=designated => $requirement" "$app"
  release_verify_app_signature "$app" "$work"
)

if [[ ${BASH_SOURCE[0]} == "$0" ]]; then
  release_sign_main "$@"
fi
