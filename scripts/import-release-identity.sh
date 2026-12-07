#!/bin/bash
set -euo pipefail

script_dir=$(cd -P -- "$(dirname "$0")" && pwd -P)
repo_root=$(cd -P -- "$script_dir/.." && pwd -P)
source "$script_dir/macos-signing-common.sh"

usage() {
  printf 'Usage: %s --private-dir ABS --identity-dir ABS --keychain ABS\n' "$0"
}

if [[ ${1:-} == --help || ${1:-} == -h ]]; then
  usage
  exit 0
fi
private_dir='' identity_dir='' keychain=''
while (( $# > 0 )); do
  [[ $# -ge 2 && -n $2 ]] || release_die "Missing value for $1."
  case $1 in
    --private-dir) [[ -z $private_dir ]] || release_die "Repeated option: $1"; private_dir=$2 ;;
    --identity-dir) [[ -z $identity_dir ]] || release_die "Repeated option: $1"; identity_dir=$2 ;;
    --keychain) [[ -z $keychain ]] || release_die "Repeated option: $1"; keychain=$2 ;;
    *) release_die "Unknown argument: $1" ;;
  esac
  shift 2
done
[[ -n $private_dir && -n $identity_dir && -n $keychain ]] || { usage >&2; exit 2; }

private_dir=$(release_canonical_path "$private_dir")
identity_dir=$(release_canonical_path "$identity_dir")
keychain=$(release_canonical_path "$keychain")
release_require_repo_external "$private_dir" "$repo_root"
release_require_dedicated_keychain "$keychain" "$repo_root"

release_identity_load "$identity_dir"
[[ $RELEASE_CERT_PROFILE == generated ]] ||
  release_die 'System Keychain identities use the existing private key in that Keychain.'
release_require_private_directory "$private_dir"
release_require_private_file "$private_dir/p12.password"
release_p12_matches "$private_dir/release.p12" "$private_dir/p12.password" \
  "$identity_dir/macos-release-cert.pem" || release_die 'The PKCS#12 does not match the approved identity.'

keychain_fingerprints() {
  /usr/bin/security find-identity -p codesigning "$keychain" |
    /usr/bin/awk '$1 ~ /^[0-9]+\)$/ && $2 ~ /^[[:xdigit:]]+$/ && length($2) == 40 { print toupper($2) }' |
    /usr/bin/sort -u
}

fingerprints=$(keychain_fingerprints)
if [[ $fingerprints == "$RELEASE_CERT_SHA1" ]]; then
  printf 'The dedicated Keychain already contains the approved signing identity.\n'
  exit 0
fi
[[ -z $fingerprints ]] || release_die 'The dedicated Keychain contains a different or additional signing identity.'

finish_import() {
  local status=$?
  if ! /usr/bin/security lock-keychain "$keychain"; then
    printf '%s\n' 'Lock the dedicated release Keychain in Keychain Access.' >&2
    if (( status == 0 )); then status=1; fi
  fi
  exit "$status"
}
trap finish_import EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
printf '%s\n' 'Unlock the dedicated Keychain and enter the PKCS#12 password when macOS prompts.' >&2
/usr/bin/security unlock-keychain "$keychain"
/usr/bin/security import "$private_dir/release.p12" -f pkcs12 -k "$keychain" -T /usr/bin/codesign
[[ $(keychain_fingerprints) == "$RELEASE_CERT_SHA1" ]] ||
  release_die 'The dedicated Keychain does not contain exactly the approved signing identity after import.'
printf 'Imported and matched the approved signing identity. SHA-256: %s\n' "$RELEASE_CERT_SHA256"
