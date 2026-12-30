#!/bin/bash
# Программы порта против живых программ оригинала.
#
#   rattle/scripts/against-original.sh [--update] ОРИГИНАЛ ПОРТ [ЧАСТЬ]...
#
# ОРИГИНАЛ — папка с bsl-indexer (собран с `--features enrichment`), code-index-guard и code-index-copy,
# ПОРТ — папка с ci_mcp, ci_copy и хуком (code-index-guard или code_index_guard, как его называет сборка Rattle). Части независимы, в CI они идут одновременно; без указания — все:
#
#   tools   приёмка: 43 инструмента на мини-базе 1С у обеих программ, запуск порта файлами из deploy/; REPORT — файл отчёта
#   server  протокол, командная строка, адреса, демон, `enrich`
#   edits   одинаковые ответы, пока файлы под обеими программами меняются; STEPS — число правок, иначе 25
#   fresh   индекс, обновлённый под работающим демоном, против построенного заново: только порт; STEPS, иначе 25
#   hook    решения хука на случайных и перебранных вводах
#   copy    копировщик: командная строка, все случаи по одному, случайные репозитории
#   tests   тесты самого оригинала, которые запускают готовую программу; нужен cargo
#   map     интерактивная карта обеих программ: порт проходит всё, что прошёл оригинал; нужен cargo, MAP — папка карты
#   signals прерванный копировщик убирает за собой. Идёт, только если назван: в сборке rustc приёма сигналов нет
#
# Отличия, о которых мы знаем, лежат в compare/known вместе с ответами; любое другое — ошибка.
set -euo pipefail

update=''
if [ "${1:-}" = --update ]; then update=--update; shift; fi
[ $# -ge 2 ] || { sed -n '2,20p' "$0"; exit 2; }
port=$(cd "$(dirname "$0")/.." && pwd)
original=$(realpath "$1") programs=$(realpath "$2"); shift 2
[ $# -gt 0 ] || set -- tools server edits fresh hook copy tests map
[ -z "${REPORT:-}" ] || REPORT=$(realpath -m "$REPORT")
[ -z "${MAP:-}" ] || MAP=$(realpath -m "$MAP")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export PYTHONDONTWRITEBYTECODE=1
cd "$port/compare"

# check ИМЯ СЦЕНАРИЙ [ДОВОД]...: весь вывод — на экран, только если сценарий упал.
check() {
  local name=$1; shift
  if ! python3 "$@" > "$work/$name.txt" 2>&1; then
    echo "$name: сценарий завершился ошибкой"; tail -n 60 "$work/$name.txt"; exit 1
  fi
  grep -E "^(совпало|ИТОГ|вызовов|случаев|зерно|коды выхода|  *итого)" "$work/$name.txt" | sed "s/^ */$name: /"
}

# Мини-база 1С из приёмки оригинала.
mini() {
  python3 -c 'import pathlib, sys; sys.path.insert(0, sys.argv[1]); import acceptance; acceptance.prepare_fixture(pathlib.Path(sys.argv[2]))' \
    "$port/scripts" "$work/mini"
}

tools() {
  # Оригинал проходит ту же приёмку: иначе опорные слова описывали бы не его, а порт.
  "$port/scripts/accept-both.sh" "$original/bsl-indexer" "$work/original.json" > "$work/tools.txt" 2>&1 || { tail -n 60 "$work/tools.txt"; exit 1; }
  "$port/scripts/accept-both.sh" "$programs/ci_mcp" "${REPORT:-$work/port.json}"
  "$port/scripts/deployment.sh" "$programs/ci_mcp"
}

server() {
  mini
  check protocol ci_mcp/protocol.py "$original/bsl-indexer" "$programs/ci_mcp" "$work/protocol"
  check cli ci_mcp/cli.py "$original/bsl-indexer" "$programs/ci_mcp" "$work/cli"
  check addresses ci_mcp/addresses.py "$original/bsl-indexer" "$programs/ci_mcp" "$work/addresses"
  check daemon ci_daemon/compare.py "$original/bsl-indexer" "$programs/ci_mcp" "$work/daemon"
  check enrich ci_mcp/enrich.py "$original/bsl-indexer" "$programs/ci_mcp" "$work/mini/repo" "$work/enrich"
  python3 known.py $update known/server.txt "$work"/{protocol,cli,addresses,daemon}.txt
}

edits() {
  mini
  # Мини-база 1С, папка порта на Rust и папка на Python.
  check edits ci_mcp/live_edits.py "$original/bsl-indexer" "$programs/ci_mcp" \
    "code:rust:$port/crates/ci_guard,mini:bsl:$work/mini/repo,pyth:python:$port/compare/ci_mcp" "${STEPS:-25}" 1 "$work"
}

fresh() {
  mini
  check fresh ci_mcp/fresh.py "$programs/ci_mcp" \
    "mini:bsl:$work/mini/repo,code:rust:$port/crates/ci_http,pyth:python:$port/compare/ci_mcp" "${STEPS:-25}" 1 "$work"
}

hook() {
  local guard=$programs/code-index-guard
  [ -e "$guard" ] || guard=$programs/code_index_guard
  export ORIG=$original/code-index-guard PORT=$guard INDEXER=$original/bsl-indexer SERVER=$programs/ci_mcp WORK=$work/hook
  mkdir "$WORK"
  check hook ci_guard/compare.py answers server 3000 1000 1 2
}

copy() {
  local pair=("$original/code-index-copy" "$programs/ci_copy")
  check words ci_copy/cli.py "${pair[@]}" "$work/words"
  check cases ci_copy/copies.py "${pair[@]}" "$original/bsl-indexer" "$programs/ci_mcp" "$work/cases"
  check random ci_copy/copies.py "${pair[@]}" "$original/bsl-indexer" "$programs/ci_mcp" "$work/random" fuzz:1:100
  python3 known.py $update known/copy.txt "$work"/{words,cases,random}.txt
}

signals() {
  check signals ci_copy/signals.py "$programs/ci_copy" "$work/signals"
}

tests() {
  PORT="$programs/ci_mcp" CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$work/target}" cargo test --locked --manifest-path original_tests/Cargo.toml
}

map() {
  local target=${CARGO_TARGET_DIR:-$work/target} out=${MAP:-$work/map}
  CARGO_TARGET_DIR=$target cargo build --release --locked --quiet --manifest-path map_dump/Cargo.toml
  python3 "$port/../tools/map/compare_port.py" --original "$original/bsl-indexer" --port "$programs/ci_mcp" --dump "$target/release/map_dump" --out "$out"
}

for part; do
  case "$part" in
    tools|server|edits|fresh|hook|copy|tests|map|signals) SECONDS=0; "$part"; echo "Часть $part пройдена за $SECONDS с."; rm -rf "${work:?}"/* ;;
    *) echo "нет части $part" >&2; exit 2 ;;
  esac
done
