# source scripts/env.sh — общие настройки сборки.
# RATTLE — каталог rattle/ внутри клона https://github.com/anthropics/rattle с готовым build/rattle.
: "${RATTLE:?укажите RATTLE=/путь/к/anthropics-rattle/rattle}"
[ -x "$RATTLE/build/rattle" ] || { echo "нет $RATTLE/build/rattle: сначала соберите компилятор (bootstrap.sh)" >&2; exit 1; }
PORT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
BAZEL=${BAZEL:-bazel}
printf 'common --override_module=rattle=%s\n' "$RATTLE" > "$PORT/user.bazelrc"
# За корпоративным прокси bcr.bazel.build бывает закрыт; у реестра есть официальное зеркало на GitHub.
[ -z "${BAZEL_REGISTRY:-}" ] || printf 'common --registry=%s\n' "$BAZEL_REGISTRY" >> "$PORT/user.bazelrc"
cd "$PORT"
