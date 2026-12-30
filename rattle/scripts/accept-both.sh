#!/bin/bash
# accept-both.sh ПРОГРАММА ОТЧЁТ: все 43 инструмента на мини-базе 1С, по stdio и по HTTP.
set -euo pipefail
: "${1:?укажите программу}" "${2:?укажите файл отчёта}"
here=$(dirname "$0"); program=$(realpath "$1")
python3 "$here/acceptance.py" --stdio "$program"
python3 "$here/acceptance.py" --binary "$program" --report "$2"
