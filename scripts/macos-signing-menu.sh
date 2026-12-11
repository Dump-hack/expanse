#!/bin/bash
# Sourced by the interactive macOS build menu.

save_macos_signing_choice() (
  set -euo pipefail
  umask 077
  local config=$1 repo=$2 path fingerprint name choice index baseline metadata selected_bundle
  local -a fingerprints=() keychains=() names=()
  while IFS= read -r path; do
    [[ -f $path ]] || continue
    while IFS=$'\t' read -r fingerprint name; do
      [[ $fingerprint =~ ^[A-F0-9]{40}$ && -n $name ]] || continue
      fingerprints+=("$fingerprint")
      keychains+=("$path")
      names+=("$name")
      printf '  %s) %s [%s]\n' "${#names[@]}" "$name" "$fingerprint"
      printf '     %s\n' "$path"
    done < <(/usr/bin/security find-identity -v -p codesigning "$path" |
      /usr/bin/awk '$1 ~ /^[0-9]+\)$/ && length($2) == 40 { print toupper($2) "\t" substr($0, index($0, "\"") + 1, length($0) - index($0, "\"")) }')
  done < <({ /usr/bin/security list-keychains -d user; printf '"%s"\n' "$RELEASE_SYSTEM_KEYCHAIN"; } |
    /usr/bin/sed -n 's/^[[:space:]]*"\(.*\)"[[:space:]]*$/\1/p' | /usr/bin/sort -u)
  [[ ${#names[@]} -gt 0 ]] || release_die '钥匙串中没有可用于代码签名的有效身份。'
  while true; do
    printf '%s' '选择签名身份编号，或输入 q 取消：'
    IFS= read -r choice || exit 1
    [[ $choice != q && $choice != Q ]] || exit 1
    if [[ $choice =~ ^[1-9][0-9]{0,4}$ ]] && (( choice <= ${#names[@]} )); then break; fi
    printf '%s\n' '请输入列表中的编号。'
  done
  index=$((choice - 1))
  fingerprint=${fingerprints[index]}
  path=${keychains[index]}
  name=${names[index]}
  selected_bundle=$(release_json_value "$repo/app/src-tauri/tauri.conf.json" identifier string)
  release_require_openssl
  mkdir -p -- "${config%/*}"
  baseline=$(/usr/bin/mktemp -d "${config%/*}/macos-identity.XXXXXXXX")
  trap '/bin/rm -rf -- "$baseline"' EXIT
  release_export_certificate "$path" 1 "$fingerprint" "$baseline/macos-release-cert.pem"
  metadata="$baseline/identity.json"
  /usr/bin/plutil -create xml1 "$metadata"
  /usr/bin/plutil -insert bundleIdentifier -string "$selected_bundle" "$metadata"
  /usr/bin/plutil -insert certificateProfile -string keychain "$metadata"
  /usr/bin/plutil -insert certificateSHA1 -string "$fingerprint" "$metadata"
  /usr/bin/plutil -insert certificateSHA256 -string \
    "$("$RELEASE_OPENSSL" x509 -in "$baseline/macos-release-cert.pem" -outform DER | release_digest 256)" "$metadata"
  /usr/bin/plutil -convert json "$metadata"
  release_identity_load "$baseline"
  /usr/bin/plutil -create xml1 "$baseline/selection.json"
  /usr/bin/plutil -insert certificateName -string "$name" "$baseline/selection.json"
  /usr/bin/plutil -insert certificateSHA1 -string "$fingerprint" "$baseline/selection.json"
  /usr/bin/plutil -insert identityDirectory -string "$baseline" "$baseline/selection.json"
  /usr/bin/plutil -insert keychain -string "$path" "$baseline/selection.json"
  /usr/bin/plutil -convert json "$baseline/selection.json"
  /bin/ln -- "$baseline/selection.json" "$config"
  trap - EXIT
  /bin/rm -- "$baseline/selection.json"
)

load_macos_signing_choice() {
  local config=$1 action=$2 repo=$3
  [[ $config == /* && $config != *[[:cntrl:]]* ]] || release_die '签名配置必须使用绝对路径。'
  if [[ ! -e $config && ! -L $config ]]; then
    if [[ $action == package ]]; then
      printf '%s' '已有 App 的公开签名基准目录（绝对路径）：'
      IFS= read -r identity_dir || exit 1
      return
    fi
    printf '%s\n' '首次签名，请选择钥匙串中有效的代码签名身份。'
    save_macos_signing_choice "$config" "$repo"
  fi
  [[ -f $config && ! -L $config ]] || release_die "无效的签名配置：$config"
  identity_dir=$(release_json_value "$config" identityDirectory string)
  keychain=$(release_json_value "$config" keychain string)
  release_identity_load "$identity_dir"
  [[ $(release_json_value "$config" certificateSHA1 string) == "$RELEASE_CERT_SHA1" ]] ||
    release_die '签名配置中的指纹与公开证书不一致。'
  printf '签名身份：%s [%s]\n' "$(release_json_value "$config" certificateName string)" "$RELEASE_CERT_SHA1"
}
