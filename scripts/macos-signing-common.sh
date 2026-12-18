#!/bin/bash
# Shared by the local macOS release scripts. Callers use Bash with pipefail.

source "$(dirname "${BASH_SOURCE[0]}")/build-messages.sh"

RELEASE_SYSTEM_KEYCHAIN=/Library/Keychains/System.keychain

release_die() {
  expanse_build_log error "$*" >&2
  exit 1
}

release_require_openssl() {
  local version
  if [[ -n ${OPENSSL:-} ]]; then
    RELEASE_OPENSSL=$(command -v "$OPENSSL") || release_die 'OPENSSL does not name an executable.'
  elif [[ -x /opt/homebrew/opt/openssl@3/bin/openssl ]]; then
    RELEASE_OPENSSL=/opt/homebrew/opt/openssl@3/bin/openssl
  elif [[ -x /usr/local/opt/openssl@3/bin/openssl ]]; then
    RELEASE_OPENSSL=/usr/local/opt/openssl@3/bin/openssl
  else
    RELEASE_OPENSSL=$(command -v openssl) || release_die 'Install OpenSSL 3 or newer.'
  fi
  version=$("$RELEASE_OPENSSL" version)
  [[ $version =~ ^OpenSSL\ [3-9]\. ]] || release_die 'Install OpenSSL 3 or newer, or set OPENSSL to its path.'
}

release_json_value() {
  /usr/bin/plutil -extract "$2" raw -expect "$3" -o - "$1"
}

release_validate_bundle_id() {
  [[ $1 =~ ^[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)+$ ]] || release_die "Invalid bundle identifier: $1"
}

release_digest() {
  /usr/bin/shasum -a "$1" | /usr/bin/awk '{print toupper($1)}'
}

release_certificate_read() {
  local cert=$1 profile=${2:-generated}
  local certificate_text signature_algorithms public_key extensions key_usage extended_usage dates start_date start end
  [[ -f $cert && ! -L $cert ]] || release_die "Missing certificate: $cert"
  /usr/bin/awk '
    NR == 1 && $0 == "-----BEGIN CERTIFICATE-----" { state = 1; next }
    state == 1 && /^[[:alnum:]+\/]+={0,2}$/ { body++; next }
    state == 1 && $0 == "-----END CERTIFICATE-----" { state = 2; next }
    { exit 1 }
    END { if (state != 2 || body == 0) exit 1 }
  ' "$cert" || release_die 'The public PEM must contain exactly one certificate.'
  certificate_text=$(LC_ALL=C "$RELEASE_OPENSSL" x509 -in "$cert" -noout -text)
  signature_algorithms=$(/usr/bin/awk '$1 == "Signature" && $2 == "Algorithm:" { print $3 }' <<< "$certificate_text")
  public_key=$(
    "$RELEASE_OPENSSL" x509 -in "$cert" -noout -pubkey |
      LC_ALL=C "$RELEASE_OPENSSL" rsa -pubin -noout -text
  ) || release_die 'The certificate public key is not RSA.'
  [[ $public_key == 'Public-Key: (4096 bit)'$'\n'* ]] ||
    release_die 'The certificate must use RSA-4096. Review any historical identity separately.'
  [[ $signature_algorithms == $'sha256WithRSAEncryption\nsha256WithRSAEncryption' ]] ||
    release_die 'The certificate must use SHA-256 with RSA.'
  case $profile in
    generated)
      extensions=$(LC_ALL=C "$RELEASE_OPENSSL" x509 -in "$cert" -noout \
        -ext basicConstraints,keyUsage,extendedKeyUsage)
      [[ $extensions == $'X509v3 Basic Constraints: critical\n    CA:FALSE\nX509v3 Key Usage: critical\n    Digital Signature\nX509v3 Extended Key Usage: \n    Code Signing' ]] ||
        release_die 'The generated certificate does not have the expected code signing extensions.'
      ;;
    system-keychain)
      # The owner's existing Keychain Access certificate has broader Key Usage.
      # Adoption is explicit and still pins the exact original leaf certificate.
      key_usage=$(LC_ALL=C "$RELEASE_OPENSSL" x509 -in "$cert" -noout -ext keyUsage)
      extended_usage=$(LC_ALL=C "$RELEASE_OPENSSL" x509 -in "$cert" -noout -ext extendedKeyUsage)
      [[ $key_usage == *'Digital Signature'* &&
         ( $extended_usage == $'X509v3 Extended Key Usage: critical\n    Code Signing' ||
           $extended_usage == $'X509v3 Extended Key Usage: \n    Code Signing' ) ]] ||
        release_die 'The existing certificate must permit digital signatures and have a Code Signing EKU.'
      ;;
    *) release_die 'Unknown certificate profile in identity.json.' ;;
  esac
  "$RELEASE_OPENSSL" verify -check_ss_sig -no-CAfile -no-CApath -no-CAstore \
    -trusted "$cert" "$cert" >/dev/null || release_die 'The certificate self-signature or validity check failed.'
  dates=$("$RELEASE_OPENSSL" x509 -in "$cert" -noout -dates -dateopt iso_8601)
  start_date=${dates%%$'\n'*}
  RELEASE_CERT_NOT_AFTER=${dates##*notAfter=}
  start=$(/bin/date -u -j -f '%Y-%m-%d %H:%M:%SZ' "${start_date#notBefore=}" +%s 2>/dev/null) ||
    release_die 'Cannot read the certificate start date.'
  end=$(/bin/date -u -j -f '%Y-%m-%d %H:%M:%SZ' "$RELEASE_CERT_NOT_AFTER" +%s 2>/dev/null) ||
    release_die 'Cannot read the certificate expiration date.'
  (( end - start == 7300 * 86400 )) || release_die 'The certificate validity period must be exactly 7300 days.'
  RELEASE_CERT_SHA256=$("$RELEASE_OPENSSL" x509 -in "$cert" -outform DER | release_digest 256)
  RELEASE_CERT_SHA1=$("$RELEASE_OPENSSL" x509 -in "$cert" -outform DER | release_digest 1)
}

release_identity_load() {
  local identity_dir=$1 metadata pinned_sha256 pinned_sha1 pinned_expiration algorithm bits
  metadata="$identity_dir/identity.json"
  [[ -d $identity_dir && ! -L $identity_dir && -f $metadata && ! -L $metadata ]] ||
    release_die "Missing public identity baseline: $identity_dir"
  RELEASE_BUNDLE_ID=$(release_json_value "$metadata" bundleIdentifier string) || release_die 'Missing bundle identifier in identity.json.'
  release_validate_bundle_id "$RELEASE_BUNDLE_ID"
  pinned_sha256=$(release_json_value "$metadata" certificateSHA256 string)
  pinned_sha1=$(release_json_value "$metadata" certificateSHA1 string)
  RELEASE_CERT_PROFILE=generated
  if /usr/bin/plutil -type certificateProfile "$metadata" >/dev/null 2>&1; then
    RELEASE_CERT_PROFILE=$(release_json_value "$metadata" certificateProfile string)
  fi
  if [[ $RELEASE_CERT_PROFILE == keychain ]]; then
    release_require_openssl
    local cert="$identity_dir/macos-release-cert.pem"
    [[ -f $cert && ! -L $cert ]] || release_die "Missing certificate: $cert"
    RELEASE_CERT_SHA256=$("$RELEASE_OPENSSL" x509 -in "$cert" -outform DER | release_digest 256)
    RELEASE_CERT_SHA1=$("$RELEASE_OPENSSL" x509 -in "$cert" -outform DER | release_digest 1)
    [[ $RELEASE_CERT_SHA256 == "$pinned_sha256" && $RELEASE_CERT_SHA1 == "$pinned_sha1" ]] ||
      release_die 'The public certificate differs from the approved identity baseline.'
    return
  fi
  pinned_expiration=$(release_json_value "$metadata" certificateNotAfter string)
  algorithm=$(release_json_value "$metadata" certificateKeyAlgorithm string)
  bits=$(release_json_value "$metadata" certificateKeyBits integer)
  [[ $algorithm == RSA && $bits == 4096 ]] || release_die 'The identity baseline does not approve RSA-4096.'
  release_require_openssl
  release_certificate_read "$identity_dir/macos-release-cert.pem" "$RELEASE_CERT_PROFILE"
  [[ $RELEASE_CERT_SHA256 == "$pinned_sha256" && $RELEASE_CERT_SHA1 == "$pinned_sha1" &&
     $RELEASE_CERT_NOT_AFTER == "$pinned_expiration" ]] || release_die 'The public certificate differs from the approved identity baseline.'
  if ! "$RELEASE_OPENSSL" x509 -in "$identity_dir/macos-release-cert.pem" -noout -checkend 15552000 >/dev/null; then
    expanse_build_log certificate "$RELEASE_CERT_SHA1" >&2
  fi
}

# Export a public leaf by fingerprint, even when several certificates have the same name.
release_export_certificate() (
  local keychain=$1 algorithm=$2 fingerprint=$3 destination=$4 work cert digest
  work=$(/usr/bin/mktemp -d)
  trap '/bin/rm -rf -- "$work"' EXIT
  /usr/bin/security find-certificate -a -p "$keychain" > "$work/certificates.pem"
  /usr/bin/awk -v dir="$work" '
    /-----BEGIN CERTIFICATE-----/ { path = dir "/certificate-" ++n ".pem" }
    path != "" { print > path }
    /-----END CERTIFICATE-----/ { close(path); path = "" }
  ' "$work/certificates.pem"
  for cert in "$work"/certificate-*.pem; do
    [[ -f $cert ]] || break
    digest=$("$RELEASE_OPENSSL" x509 -in "$cert" -outform DER | release_digest "$algorithm")
    if [[ $digest == "$fingerprint" ]]; then
      /bin/cp -- "$cert" "$destination"
      exit 0
    fi
  done
  release_die 'The selected public certificate was not found in the signing Keychain.'
)

release_write_identity_metadata() {
  local metadata=$1 bundle_id=$2 profile=$3
  /bin/cat > "$metadata" <<EOF
{
  "bundleIdentifier": "$bundle_id",
  "certificateProfile": "$profile",
  "certificateSHA256": "$RELEASE_CERT_SHA256",
  "certificateSHA1": "$RELEASE_CERT_SHA1",
  "certificateKeyAlgorithm": "RSA",
  "certificateKeyBits": 4096,
  "certificateNotAfter": "$RELEASE_CERT_NOT_AFTER"
}
EOF
}

release_identity_requirement() {
  printf 'identifier "%s" and certificate leaf = H"%s"\n' "$RELEASE_BUNDLE_ID" "$RELEASE_CERT_SHA1"
}

release_canonical_path() {
  local path=${1%/} parent leaf
  [[ $path == /* && $path != *$'\n'* ]] || release_die "Expected an absolute path: $1"
  leaf=${path##*/}
  [[ -n $leaf && $leaf != . && $leaf != .. ]] || release_die "Invalid path: $1"
  parent=$(cd -P -- "$(/usr/bin/dirname "$path")" && pwd -P) ||
    release_die "The parent directory must exist: $1"
  printf '%s/%s\n' "${parent%/}" "$leaf"
}

release_require_repo_external() {
  [[ $1 != "$2" && $1 != "$2/"* ]] || release_die 'Store secret material and the dedicated Keychain outside the repository.'
}

release_require_dedicated_keychain() {
  local keychain=$1 repository=$2 default_path
  [[ -f $keychain && ! -L $keychain && -O $keychain ]] ||
    release_die 'Choose an existing dedicated user-owned Keychain.'
  case $keychain in
    */login.keychain|*/login.keychain-db|/Library/Keychains/*|/System/Library/Keychains/*)
      release_die 'Choose a dedicated Keychain for this identity.' ;;
  esac
  release_require_repo_external "$keychain" "$repository"
  default_path=$(
    /usr/bin/security default-keychain -d user 2>/dev/null |
      /usr/bin/sed -n 's/^[[:space:]]*"\(.*\)"[[:space:]]*$/\1/p'
  ) || default_path=''
  [[ -z $default_path || $keychain != "$(release_canonical_path "$default_path")" ]] ||
    release_die 'The dedicated signing Keychain must be separate from the user default.'
}

release_require_private_directory() {
  [[ -d $1 && ! -L $1 && -O $1 && $(/usr/bin/stat -f %Lp "$1") == 700 ]] ||
    release_die "The private directory must be owned by this account with mode 0700: $1"
}

release_require_private_file() {
  [[ -f $1 && ! -L $1 && -O $1 && $(/usr/bin/stat -f %Lp "$1") == 600 ]] ||
    release_die "The private file must be owned by this account with mode 0600: $1"
}

release_private_key_check() {
  local private_dir=$1 key_digest pin_digest private_sha256
  release_require_private_file "$private_dir/release-key.pem"
  release_require_private_file "$private_dir/rsa.password"
  release_require_private_file "$private_dir/release-cert.pem"
  [[ $(/usr/bin/head -n 1 "$private_dir/release-key.pem") == '-----BEGIN ENCRYPTED PRIVATE KEY-----' ]] ||
    release_die 'The RSA private key must be stored as encrypted PKCS#8.'
  private_sha256=$("$RELEASE_OPENSSL" x509 -in "$private_dir/release-cert.pem" -outform DER | release_digest 256)
  [[ $private_sha256 == "$RELEASE_CERT_SHA256" ]] || release_die 'The private copy of the certificate differs from the approved pin.'
  key_digest=$(
    "$RELEASE_OPENSSL" pkey -in "$private_dir/release-key.pem" \
      -passin "file:$private_dir/rsa.password" -pubout -outform DER | release_digest 256
  ) || release_die 'Cannot decrypt the original RSA private key.'
  pin_digest=$(
    "$RELEASE_OPENSSL" x509 -in "$private_dir/release-cert.pem" -pubkey -noout |
      "$RELEASE_OPENSSL" pkey -pubin -outform DER | release_digest 256
  )
  [[ $key_digest == "$pin_digest" ]] || release_die 'The private key does not match the approved certificate.'
}

release_p12_matches() {
  local p12=$1 password_file=$2 pin_cert=$3 public_certs p12_sha256 p12_key_digest pin_digest
  [[ -f $p12 && ! -L $p12 && -O $p12 && $(/usr/bin/stat -f %Lp "$p12") == 600 ]] || return 1
  public_certs=$("$RELEASE_OPENSSL" pkcs12 -in "$p12" -passin "file:$password_file" -nokeys) || return 1
  [[ $(printf '%s\n' "$public_certs" | /usr/bin/grep -c '^-----BEGIN CERTIFICATE-----$') == 1 ]] || return 1
  p12_sha256=$(printf '%s\n' "$public_certs" | "$RELEASE_OPENSSL" x509 -outform DER | release_digest 256) || return 1
  [[ $p12_sha256 == "$RELEASE_CERT_SHA256" ]] || return 1
  p12_key_digest=$(
    "$RELEASE_OPENSSL" pkcs12 -in "$p12" -passin "file:$password_file" -nocerts -noenc |
      /usr/bin/awk '/^-----BEGIN .*PRIVATE KEY-----$/ { n++ } { print } END { if (n != 1) exit 1 }' |
      "$RELEASE_OPENSSL" pkey -pubout -outform DER | release_digest 256
  ) || return 1
  pin_digest=$(
    "$RELEASE_OPENSSL" x509 -in "$pin_cert" -pubkey -noout |
      "$RELEASE_OPENSSL" pkey -pubin -outform DER | release_digest 256
  ) || return 1
  [[ $p12_key_digest == "$pin_digest" ]]
}
