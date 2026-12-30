#!/bin/bash
# fetch-compiler.sh КАТАЛОГ: клон Rattle нужной версии и готовый компилятор в нём.
# RATTLE_COMPILER_URL — адрес файла build/rattle, собранного bootstrap.sh; имя на .xz значит, что он сжат.
# RATTLE_COMPILER_SHA256 — сумма самого build/rattle, уже распакованного.
# Сумма обязательна: проверку доказательств выполняет сам этот файл, подменённый «докажет» что угодно.
set -euo pipefail
: "${1:?укажите каталог}" "${RATTLE_COMPILER_URL:?}" "${RATTLE_COMPILER_SHA256:?}"
commit=$(cat "$(dirname "$0")/rattle-commit")
git init -q "$1"
git -C "$1" fetch -q --depth 1 https://github.com/anthropics/rattle.git "$commit"
git -C "$1" checkout -q FETCH_HEAD
mkdir -p "$1/rattle/build"
curl -fsSL --retry 3 "$RATTLE_COMPILER_URL" |
  case "$RATTLE_COMPILER_URL" in *.xz) xz -dc ;; *) cat ;; esac > "$1/rattle/build/rattle"
echo "$RATTLE_COMPILER_SHA256  $1/rattle/build/rattle" | sha256sum --check --quiet
chmod +x "$1/rattle/build/rattle"
