#!/bin/bash
# Сборка компилятора Rattle, которая продолжается с места остановки. bootstrap.sh сам
# удаляет готовые этапы, а сборка идёт часами. Этап 0 должен быть уже пройден.
# В незаконченном этапе готовые файлы остаются, а записанные за последние три минуты перед
# обрывом удаляются: машина могла выключиться, не дописав их на диск.
#
#   JOBS=4 resume-bootstrap.sh ПУТЬ/К/anthropics-rattle/rattle
set -euo pipefail
cd "${1:?укажите папку rattle/ клона anthropics/rattle}"
source bootstrap/steps.sh
export ANTT_CACHE_DIR=$PWD/build/stage1/antt-cache
mkdir -p build/stage{1..5}
done_mark() { touch "build/stage$1/.finished"; echo "Stage $1 finished $(date -u +%H:%M)"; }
finished() { [ -e "build/stage$1/.finished" ]; }

eval "original_$(declare -f step)"
# step КОМПИЛЯТОР ПАПКА КРЕЙТ ШАГ ...
step() {
  local output="$2/$(name "$3").$4"
  [ "$4" != link ] && [ -s "$output" ] && return 0
  original_step "$@"
}
# Как в steps.sh, но готовые части не запускаются заданиями: оболочка забывает номера давно
# закончившихся, и wait на них падает.
ready() { [ -s "$1/$(name "$2").$3" ]; }
compile() {
  local crate job jobs=()
  for crate in $(crates "$3"); do
    echo "  $(name "$crate")"
    if ! ready "$2" "$crate" "${4:-object}"; then source_step "$1" "$2" "$crate" "${4:-object}" & jobs+=($!); fi
    if ! ready "$2" "$crate" interface; then source_step "$1" "$2" "$crate" interface; fi &
    job=$!
    source_step "$1" "$2" "$crate" codegen-interface
    wait $job
  done
  for job in "${jobs[@]}"; do wait "$job"; done
}
optimize() {
  local crate job jobs=()
  compile "$1" "$2" compiler/cli/rattle bodies
  for crate in $(crates compiler/cli/rattle); do
    ready "$2" "$crate" object && continue
    [ ${#jobs[@]} -lt "$(nproc)" ] || { wait "${jobs[0]}"; jobs=("${jobs[@]:1}"); }
    optimize_crate "$1" "$2" "$crate" "${@:3}" &
    jobs+=($!)
  done
  for job in "${jobs[@]}"; do wait "$job"; done
}
drop_last() {
  local last
  last=$(find "$1" -maxdepth 1 -type f -printf '%T@\n' | sort -n | tail -1)
  [ -n "$last" ] || return 0
  find "$1" -maxdepth 1 -type f \( -newermt "@$((${last%.*} - 180))" -o -size 0 \) -print -delete | wc -l
}

if ! finished 1; then
  echo "Stage 1"; compile_with_antt build/stage1/bootstrap; done_mark 1
fi
if ! finished 2; then
  echo "Stage 2, удалено ненадёжных файлов: $(drop_last build/stage2)"
  compile_with_prover build/stage1/bootstrap build/stage2; build_image
  link build/stage1/bootstrap build/stage2 rattle --image $image; done_mark 2
fi
if ! finished 3; then
  echo "Stage 3, удалено ненадёжных файлов: $(drop_last build/stage3)"
  optimize build/stage2/rattle build/stage3
  link build/stage2/rattle build/stage3 rattle --image $image; done_mark 3
fi
for stage in 4 5; do
  finished $stage && continue
  echo "Stage $stage, удалено ненадёжных файлов: $(drop_last build/stage$stage)"
  optimize build/stage$((stage - 1))/rattle build/stage$stage -O3 --profile compiler/cli/rattle/profile.txt
  link build/stage$((stage - 1))/rattle build/stage$stage rattle --image $image; done_mark $stage
done
rm -f build/stage4/.finished build/stage5/.finished
diff --recursive --brief build/stage4 build/stage5
install build/stage5/rattle build/rattle
echo "Stages 4 and 5 are equal."; sha256sum build/rattle
