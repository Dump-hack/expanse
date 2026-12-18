#!/bin/bash
set -euo pipefail
root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)
cd "$root"

check_language() (
  export EXPANSE_BUILD_LANG=$1
  source scripts/build-messages.sh
  [[ $expanse_log_language == "$2" ]]
  [[ $(expanse_build_log build 'Mac %s') == "$3: Mac %s" ]]
  for key in ready app dmg installer revision changes verified signed unsigned missing no_installer failed certificate error; do
    [[ $(expanse_build_log "$key" 'a path') == ?*': a path' ]]
  done
)
check_language zh-Hans-CN zh 正在构建
check_language en_US.UTF-8 en Building
check_language ja_JP ja ビルド中
check_language fr-FR fr 'Compilation en cours'
check_language de_DE de 'Build läuft'
check_language es es Compilando
check_language pt-BR pt Compilando
check_language C.UTF-8 en Building
check_language unknown en Building

for script in ./build-app.sh ./scripts/build-app.sh; do
  menu=$(EXPANSE_BUILD_LANG=zh "$script" <<< $'invalid\nq')
  [[ $menu == *'11) Windows development installers'* && $menu == *'Invalid option.'* ]]
  [[ $menu == "$(EXPANSE_BUILD_LANG=en "$script" <<< $'invalid\nq')" ]]
  if error=$(EXPANSE_BUILD_LANG=zh "$script" <<< $'2\ninvalid' 2>&1); then exit 1; fi
  [[ $error == *'Enter arm64, x86_64, or both.'* ]]
done
echo 'Build language and English menu checks passed.'
