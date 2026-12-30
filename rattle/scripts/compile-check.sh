#!/bin/bash
# Принимает ли компилятор Rattle код порта: разбор, типы, заимствования и машинный код.
# Доказательств НЕ проверяет. Bazel не нужен, годится и компилятор первого этапа сборки.
#
#   compile-check.sh ИСХОДНИКИ_RATTLE КОМПИЛЯТОР ПАПКА [КРЕЙТ]...
#
# Без имён крейтов проверяет все. В ПАПКЕ остаются собранные библиотеки, повторный запуск их берёт.
# Программы (src/main.rs) ещё и связываются: готовый файл — ПАПКА/ИМЯ.
set -uo pipefail

[ $# -ge 3 ] || { sed -n '2,8p' "$0"; exit 2; }
sources=$(realpath "$1") compiler=$(realpath "$2"); mkdir -p "$3"; out=$(realpath "$3"); shift 3
port=$(realpath "$(dirname "$0")/..")
library=core,os,access,heap,global,alloc,std

# Папка крейта: библиотека Rattle или крейт порта.
folder() { [ -d "$port/crates/$1" ] && echo "$port/crates/$1" || echo "$sources/library/$1"; }

root() { ls "$(folder "$1")"/src/{lib,main}.{rt,rs} 2>/dev/null | head -1; }

# Прямые зависимости по BUILD.bazel. От core зависят все.
dependencies() {
  [ "$1" = core ] || echo core
  sed -En 's#^ *(deps = \[)?"(@rattle)?//(library|crates)/([a-z0-9_]+)(:[a-z0-9_]+)?".*#\4#p' "$(folder "$1")/BUILD.bazel"
}

declare -A seen
order=()
visit() {
  local below
  [ -z "${seen[$1]:-}" ] || return 0
  seen[$1]=yes
  for below in $(dependencies "$1"); do visit "$below"; done
  order+=("$1")
}

# step КРЕЙТ ШАГ КОРЕНЬ ЗАВИСИМОСТЬ...
step() {
  local below options=()
  for below in "${@:4}"; do
    options+=(--interface "$out/$below.interface" --codegen-interface "$out/$below.codegen-interface")
  done
  [ "$2" != object ] || options+=(--baseline)
  "$compiler" "$2" --library-crates $library --crate-name "$1" --output "$out/$1.$2" "${options[@]}" "$3"
}

# steps КРЕЙТ КОРЕНЬ ЗАВИСИМОСТЬ...
steps() {
  local kind start=$SECONDS
  : > "$out/$1.log"
  for kind in interface codegen-interface object; do
    step "$1" "$kind" "${@:2}" >> "$out/$1.log" 2>&1 && continue
    rm -f "$out/$1.codegen-interface"
    echo "ОШИБКА  $1, ошибок: $(grep -c '^error' "$out/$1.log"), журнал $out/$1.log"
    return 1
  done
  echo "ПРИНЯТ  $1, $((SECONDS - start)) с"
}

# link ПРОГРАММА КРЕЙТ...: связывает объектный код программы и всех крейтов под ней.
link() {
  local below objects=()
  for below; do objects+=("$out/$below.object"); done
  if "$compiler" link --library-crates $library --crate-name "$1" --output "$out/$1" --unproved "${objects[@]}" > "$out/$1.link.log" 2>&1
  then echo "ПРОГРАММА $out/$1"
  else echo "НЕ СВЯЗАНА $1, журнал $out/$1.link.log"; return 1; fi
}

# Крейты под этим и он сам.
below() ( seen=() order=(); visit "$1"; echo "${order[@]}" )

if [ $# = 0 ]; then
  for path in "$port"/crates/*/; do visit "$(basename "$path")"; done
else
  for name; do visit "$name"; done
fi

failed=()
for name in "${order[@]}"; do
  if [[ ",$library," == *",$name,"* && -s "$out/$name.object" ]]; then continue; fi
  blocked=
  for below in $(dependencies "$name"); do [ -s "$out/$below.codegen-interface" ] || blocked=$below; done
  if [ -n "$blocked" ]; then echo "ПРОПУСК $name: не собран $blocked"; failed+=("$name"); continue; fi
  steps "$name" "$(root "$name")" $(dependencies "$name") || { failed+=("$name"); continue; }

  # Программа: src/main.rs сама по себе или рядом с библиотекой, тогда её имя — в rattle_binary.
  main=$(ls "$(folder "$name")"/src/main.{rt,rs} 2>/dev/null | head -1)
  [ -n "$main" ] || continue
  if [ "$main" = "$(root "$name")" ]; then link "$name" $(below "$name" | sed "s/ $name\$//") || failed+=("$name"); continue; fi
  # Правил сборки бывает два: вторым собирают ту же программу с другими настройками.
  program=$(sed -n '/^rattle_binary(/,/^)/s/^ *name = "\(.*\)",/\1/p' "$(folder "$name")/BUILD.bazel" | head -1)
  steps "$program" "$main" $(below "$name") && link "$program" $(below "$name") || failed+=("$program")
done
[ ${#failed[@]} = 0 ] || { echo "Не приняты: ${failed[*]}"; exit 1; }
echo "Приняты все: ${#order[@]}. Доказательства этим не проверяются."
