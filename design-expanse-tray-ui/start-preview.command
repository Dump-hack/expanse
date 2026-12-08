#!/bin/bash
set -euo pipefail

cd -- "$(dirname -- "${BASH_SOURCE[0]}")"

# A Terminal window opened from Finder may have a shorter PATH.
export PATH="$PATH:/opt/homebrew/bin:/usr/local/bin:$HOME/.local/bin"
if ! command -v node >/dev/null || ! command -v npm >/dev/null; then
  printf '%s\n' '请先安装 Node.js（包含 npm），再运行此脚本。' >&2
  exit 1
fi

installed_lock=node_modules/.package-lock.json
if [[ ! -x node_modules/.bin/vite || ! -f "$installed_lock" ||
      package.json -nt "$installed_lock" || package-lock.json -nt "$installed_lock" ]]; then
  printf '%s\n' '正在安装托盘原型的依赖…'
  npm ci --include=dev --no-audit --no-fund
fi

printf '%s\n' '正在启动托盘原型。按 Ctrl+C 停止预览。'
exec npm run dev -- --host 127.0.0.1 --open
