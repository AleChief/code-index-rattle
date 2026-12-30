#!/bin/bash
# Быстрая сборка программы компилятором Rattle, БЕЗ доказательств: секунды вместо часов.
#
#   build.sh ИСХОДНИКИ_RATTLE ПРОГРАММА ВЫХОД [ОПЦИЯ]...
#
# ПРОГРАММА: ci_mcp — сервер, code_index_guard — хук. С опцией -O3 получается выпускной вариант, около минуты.
# Нужен готовый ИСХОДНИКИ_RATTLE/build/rattle.
set -euo pipefail
[ $# -ge 3 ] || { sed -n '2,7p' "$0"; exit 2; }
sources=$(realpath "$1") program=$2 output=$3; shift 3
port=$(realpath "$(dirname "$0")/..")

folder() { [ -d "$port/crates/$1" ] && echo "$port/crates/$1" || echo "$sources/library/$1"; }

# Прямые зависимости по BUILD.bazel. От core зависят все.
dependencies() {
  [ "$1" = core ] || echo core
  sed -En 's#^ *(deps = \[)?"(@rattle)?//(library|crates)/([a-z0-9_]+)(:[a-z0-9_]+)?".*#\4#p' "$(folder "$1")/BUILD.bazel"
}

declare -A seen
crates=()
# visit КРЕЙТ: сначала всё, что ниже него.
visit() {
  local below root
  [ -z "${seen[$1]:-}" ] || return 0
  seen[$1]=yes
  for below in $(dependencies "$1"); do visit "$below"; done
  root=$(ls "$(folder "$1")"/src/{lib,main}.{rt,rs} 2>/dev/null | head -1 || true)
  crates+=("$1=$root$(dependencies "$1" | sed 's/^/,/' | tr -d '\n')")
}

if [ -d "$port/crates/$program" ]; then
  visit "$program"
else  # программа рядом с библиотекой: её имя — в rattle_binary
  owner=$(grep -l "^ *name = \"$program\"" "$port"/crates/*/BUILD.bazel | head -1) || { echo "нет программы $program" >&2; exit 2; }
  owner=$(basename "$(dirname "$owner")")
  visit "$owner"; visit std
  crates+=("$program=$(folder "$owner")/src/main.rs,$owner,core,std")
fi
exec "$sources/build/rattle" build --unproved --library-crates core,os,access,heap,global,alloc,std \
  --crate-name "$program" --output "$output" "$@" "${crates[@]}"
