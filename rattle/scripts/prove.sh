#!/bin/bash
# prove.sh [ПАРАМЕТР_BAZEL...] [ЦЕЛЬ...]: сборка с доказательствами. Ошибка доказательства — ошибка сборки.
# Цель начинается с // или @. Нет ни одной — доказывается всё дерево: bazel без целей ничего не делает и сообщает об успехе.
set -euo pipefail
source "$(dirname "$0")/env.sh"
has_target=
for argument in "$@"; do
  case $argument in
    //* | @*) has_target=1 ;;
  esac
done
[ -n "$has_target" ] || set -- "$@" //crates/...
exec "$BAZEL" build "$@"
