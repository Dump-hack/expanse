#!/bin/bash
set -euo pipefail
umask 077

script_dir=$(cd -P -- "$(dirname "$0")" && pwd -P)
repo_root=$(cd -P -- "$script_dir/.." && pwd -P)
source "$script_dir/macos-signing-common.sh"

usage() {
  printf '%s\n' "Usage: $0 {--initialize|--check|--rebuild-p12} --private-dir ABS --identity-dir ABS [--bundle-id ID]" \
    "       $0 --use-system-keychain --identity-dir ABS --certificate-sha256 SHA256"
}

case ${1:-} in
  -h|--help) usage; exit 0 ;;
  --initialize|--check|--rebuild-p12|--use-system-keychain) mode=$1; shift ;;
  *) usage >&2; exit 2 ;;
esac

private_dir='' identity_dir='' bundle_id='' certificate_sha256=''
while (( $# > 0 )); do
  [[ $# -ge 2 && -n $2 ]] || release_die "Missing value for $1."
  case $1 in
    --private-dir) [[ -z $private_dir ]] || release_die "Repeated option: $1"; private_dir=$2 ;;
    --identity-dir) [[ -z $identity_dir ]] || release_die "Repeated option: $1"; identity_dir=$2 ;;
    --bundle-id) [[ -z $bundle_id ]] || release_die "Repeated option: $1"; bundle_id=$2 ;;
    --certificate-sha256)
      [[ -z $certificate_sha256 ]] || release_die "Repeated option: $1"
      certificate_sha256=$(printf '%s' "$2" | /usr/bin/tr '[:lower:]' '[:upper:]')
      ;;
    *) release_die "Unknown argument: $1" ;;
  esac
  shift 2
done
[[ -n $identity_dir ]] || release_die 'Specify --identity-dir.'
identity_dir=$(release_canonical_path "$identity_dir")

private_lock='' identity_lock='' private_tmp='' identity_tmp='' p12_tmp=''
cleanup() {
  if [[ -n $p12_tmp ]]; then /bin/rm -f -- "$p12_tmp"; fi
  if [[ -n $private_tmp ]]; then /bin/rm -rf -- "$private_tmp"; fi
  if [[ -n $identity_tmp ]]; then /bin/rm -rf -- "$identity_tmp"; fi
  if [[ -n $private_lock ]]; then /bin/rmdir -- "$private_lock"; fi
  if [[ -n $identity_lock ]]; then /bin/rmdir -- "$identity_lock"; fi
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

lock_directory() {
  local lock_name=$1 lock_path=$2
  /bin/mkdir -m 700 -- "$lock_path" ||
    release_die "Identity operation already in progress or lock unavailable: $lock_path"
  printf -v "$lock_name" '%s' "$lock_path"
}

use_system_identity() {
  [[ -z $private_dir && -z $bundle_id && $certificate_sha256 =~ ^[A-F0-9]{64}$ ]] ||
    release_die 'Select the existing System Keychain identity by its SHA-256 fingerprint.'
  release_require_repo_external "$identity_dir" "$repo_root"
  bundle_id=$(release_json_value "$repo_root/app/src-tauri/tauri.conf.json" identifier string)
  release_validate_bundle_id "$bundle_id"
  lock_directory identity_lock "$identity_dir.lock"
  if [[ -e $identity_dir || -L $identity_dir ]]; then
    release_identity_load "$identity_dir"
    [[ $RELEASE_CERT_PROFILE == system-keychain && $RELEASE_BUNDLE_ID == "$bundle_id" &&
       $RELEASE_CERT_SHA256 == "$certificate_sha256" ]] ||
      release_die 'The existing local baseline is different. Preserve and review it before switching identities.'
    printf 'Verified existing System Keychain baseline for %s. SHA-256: %s\n' "$bundle_id" "$RELEASE_CERT_SHA256"
    return
  fi
  release_require_openssl
  identity_tmp=$(/usr/bin/mktemp -d "${identity_dir%/*}/.expanse-system-identity.XXXXXX")
  /usr/bin/security find-certificate -p -c Expanse_sign "$RELEASE_SYSTEM_KEYCHAIN" \
    > "$identity_tmp/macos-release-cert.pem"
  release_certificate_read "$identity_tmp/macos-release-cert.pem" system-keychain
  [[ $RELEASE_CERT_SHA256 == "$certificate_sha256" ]] ||
    release_die 'The Expanse_sign certificate does not match the selected fingerprint.'
  /usr/bin/security find-identity -p codesigning "$RELEASE_SYSTEM_KEYCHAIN" |
    /usr/bin/awk -v pin="$RELEASE_CERT_SHA1" 'toupper($2) == pin { found = 1 } END { exit !found }' ||
    release_die 'No matching code signing identity with a private key was found in the System Keychain.'
  release_write_identity_metadata "$identity_tmp/identity.json" "$bundle_id" system-keychain
  release_identity_load "$identity_tmp"
  [[ ! -e $identity_dir && ! -L $identity_dir ]] ||
    release_die 'Another identity baseline appeared while saving this certificate.'
  /bin/mv -- "$identity_tmp" "$identity_dir"
  identity_tmp=''
  printf 'Pinned the existing System Keychain identity for %s. SHA-256: %s\n' "$bundle_id" "$RELEASE_CERT_SHA256"
}

if [[ $mode == --use-system-keychain ]]; then
  use_system_identity
  exit 0
fi
[[ -n $private_dir && -z $certificate_sha256 ]] || release_die 'Specify --private-dir without --certificate-sha256.'
if [[ $mode == --initialize && -z $bundle_id ]]; then
  bundle_id=$(release_json_value "$repo_root/app/src-tauri/tauri.conf.json" identifier string)
fi
if [[ -n $bundle_id ]]; then
  release_validate_bundle_id "$bundle_id"
fi
private_dir=$(release_canonical_path "$private_dir")
release_require_repo_external "$private_dir" "$repo_root"
[[ $private_dir != "$identity_dir" && $private_dir != "$identity_dir/"* && $identity_dir != "$private_dir/"* ]] ||
  release_die 'The public baseline and private directories must be separate.'

assert_bundle_id() {
  [[ -z $bundle_id || $bundle_id == "$RELEASE_BUNDLE_ID" ]] ||
    release_die 'The requested bundle identifier differs from the approved identity.'
}

export_p12() {
  local directory=$1 output=$2
  "$RELEASE_OPENSSL" pkcs12 -export \
    -inkey "$directory/release-key.pem" -passin "file:$directory/rsa.password" \
    -in "$directory/release-cert.pem" -name 'Expanse Release Signing' \
    -passout "file:$directory/p12.password" -out "$output"
}

init_identity() {
  release_require_openssl
  private_tmp=$(/usr/bin/mktemp -d "$(/usr/bin/dirname "$private_dir")/.expanse-release-private.XXXXXX")
  identity_tmp=$(/usr/bin/mktemp -d "$(/usr/bin/dirname "$identity_dir")/.expanse-release-public.XXXXXX")

  "$RELEASE_OPENSSL" rand -hex 32 > "$private_tmp/rsa.password"
  "$RELEASE_OPENSSL" rand -hex 32 > "$private_tmp/p12.password"
  printf '%s\n' 'Generating an encrypted RSA-4096 signing key.' >&2
  # OpenSSL prints a progress stream during key generation. Print its log only on failure.
  if ! "$RELEASE_OPENSSL" genpkey -algorithm RSA \
    -pkeyopt rsa_keygen_bits:4096 -aes-256-cbc -pass "file:$private_tmp/rsa.password" \
    -out "$private_tmp/release-key.pem" 2>"$private_tmp/keygen.log"; then
    /bin/cat "$private_tmp/keygen.log" >&2
    release_die 'RSA key generation failed.'
  fi
  /bin/rm "$private_tmp/keygen.log"
  "$RELEASE_OPENSSL" req -new -x509 -sha256 -days 7300 -key "$private_tmp/release-key.pem" \
    -passin "file:$private_tmp/rsa.password" -subj '/CN=Expanse Release Signing/O=Expanse' \
    -addext 'basicConstraints=critical,CA:FALSE' -addext 'keyUsage=critical,digitalSignature' \
    -addext 'extendedKeyUsage=codeSigning' -out "$private_tmp/release-cert.pem"
  export_p12 "$private_tmp" "$private_tmp/release.p12"

  /usr/bin/install -m 644 "$private_tmp/release-cert.pem" "$identity_tmp/macos-release-cert.pem"
  release_certificate_read "$identity_tmp/macos-release-cert.pem"
  release_write_identity_metadata "$identity_tmp/identity.json" "$bundle_id" generated
  /bin/chmod 644 "$identity_tmp/identity.json"
  /bin/chmod 755 "$identity_tmp"
  release_identity_load "$identity_tmp"
  release_private_key_check "$private_tmp"
  release_p12_matches "$private_tmp/release.p12" "$private_tmp/p12.password" \
    "$identity_tmp/macos-release-cert.pem" || release_die 'The generated PKCS#12 does not match the new identity.'

  # Each directory is published by a same-parent rename while both locks are held.
  [[ ! -e $private_dir && ! -L $private_dir && ! -e $identity_dir && ! -L $identity_dir ]] ||
    release_die 'An identity directory appeared during initialization. No existing identity was replaced.'
  /bin/mv -- "$private_tmp" "$private_dir"
  private_tmp=''
  if ! /bin/mv -- "$identity_tmp" "$identity_dir"; then
    pending_identity=$identity_tmp
    identity_tmp=''
    release_die "The private identity was saved, but the public baseline could not be installed. Preserve and review the baseline at $pending_identity."
  fi
  identity_tmp=''
  printf 'Initialized local signing identity for %s. SHA-256: %s\n' "$RELEASE_BUNDLE_ID" "$RELEASE_CERT_SHA256"
}

if [[ $mode != --check ]]; then
  lock_directory private_lock "$private_dir.lock"
  lock_directory identity_lock "$identity_dir.lock"
fi
if [[ $mode == --initialize && ! -e $private_dir && ! -L $private_dir &&
      ! -e $identity_dir && ! -L $identity_dir ]]; then
  init_identity
  exit 0
fi

release_identity_load "$identity_dir"
[[ $RELEASE_CERT_PROFILE == generated ]] ||
  release_die 'Use --use-system-keychain to check the existing System Keychain baseline.'
assert_bundle_id
release_require_private_directory "$private_dir"
release_private_key_check "$private_dir"
release_require_private_file "$private_dir/p12.password"
if release_p12_matches "$private_dir/release.p12" "$private_dir/p12.password" \
  "$identity_dir/macos-release-cert.pem" 2>/dev/null; then
  printf 'Verified existing signing identity for %s. SHA-256: %s\n' "$RELEASE_BUNDLE_ID" "$RELEASE_CERT_SHA256"
  exit 0
fi
[[ $mode == --rebuild-p12 ]] || release_die 'The PKCS#12 is missing or invalid. Restore the original identity or use --rebuild-p12.'

p12_tmp=$(/usr/bin/mktemp "$private_dir/.release.p12.XXXXXX")
export_p12 "$private_dir" "$p12_tmp"
release_p12_matches "$p12_tmp" "$private_dir/p12.password" \
  "$identity_dir/macos-release-cert.pem" || release_die 'The rebuilt PKCS#12 does not match the approved identity.'
if [[ -e $private_dir/release.p12 || -L $private_dir/release.p12 ]]; then
  release_require_private_file "$private_dir/release.p12"
  /bin/ln -- "$private_dir/release.p12" "$private_dir/release.p12.previous" ||
    release_die 'Cannot preserve the previous PKCS#12 without overwriting a backup.'
fi
/bin/mv -f -- "$p12_tmp" "$private_dir/release.p12"
p12_tmp=''
printf 'Rebuilt PKCS#12 from the original key and certificate. SHA-256: %s\n' "$RELEASE_CERT_SHA256"
