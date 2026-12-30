#!/bin/bash
# Проверка образа порта и docker-compose.yml. Возвращает 0 или 1.
#
#   rattle/deploy/test-docker.sh                      собрать образ из rattle/deploy/Dockerfile и проверить
#   rattle/deploy/test-docker.sh --proved ci_mcp.o3   то же для образа с доказанной программой
#   rattle/deploy/test-docker.sh --image ИМЯ          проверить готовый образ
#
# Нужны Docker с compose, bash, python3 и curl. Образ, собранный здесь, в конце удаляется (--keep оставляет его).
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
image=""
proved=""
keep=false
while [ $# -gt 0 ]; do
  case "$1" in
    --image) image=$2; shift 2 ;;
    --proved) proved=$(realpath "$2"); shift 2 ;;
    --keep) keep=true; shift ;;
    *) echo "неизвестный ключ $1" >&2; exit 1 ;;
  esac
done

work=$(mktemp -d)
mark=citest$$
built=""
project() { docker compose --env-file "$work/env" -p "$mark" -f "$here/docker-compose.yml" "$@"; }
finish() {
  local code=$?
  if [ $code -ne 0 ]; then echo "--- журнал контейнера"; project logs --tail 40 2>&1 || true; fi
  project down -v -t 1 > /dev/null 2>&1 || true
  if [ -n "$built" ] && ! $keep; then docker image rm -f "$built" > /dev/null 2>&1 || true; fi
  # Файлы в томах принадлежат пользователю образа: удаляет их контейнер.
  docker run --rm -v "$work:/work" --entrypoint rm debian:trixie-slim -rf /work/repos > /dev/null 2>&1 || true
  rm -rf "${work:?}"
}
trap finish EXIT
fail() { echo "НЕ ПРОШЛО: $*"; exit 1; }
passed() { echo "прошло: $*"; }
now() { echo $(($(date +%s%N) / 1000000)); }

# ---- Образ
if [ -z "$image" ]; then
  image=code-index-test:$$
  built=$image
  if [ -n "$proved" ]; then
    mkdir "$work/program"
    cp "$proved" "$work/program/ci_mcp.o3"
    docker build -q -f "$here/Dockerfile" --target proved --build-context program="$work/program" -t "$image" "$root" > /dev/null \
      || fail "образ с доказанной программой не собрался"
  else
    docker build -q -f "$here/Dockerfile" -t "$image" "$root" > /dev/null || fail "образ не собрался"
  fi
fi
size=$(docker image inspect "$image" --format '{{.Size}}')
passed "образ $image собран, размер $((size / 1000000)) МБ"
[ "$(docker run --rm --entrypoint id "$image" -u)" != 0 ] || fail "в образе пользователь root"
docker run --rm --entrypoint git "$image" --version > /dev/null || fail "в образе нет git"
docker image inspect "$image" --format '{{json .Config.Healthcheck}}' | grep -q cache-stats || fail "в образе нет HEALTHCHECK"
passed "пользователь не root, есть git и HEALTHCHECK"

# ---- Два репозитория разных языков; оба подключены только для чтения
mkdir -p "$work/repos/erp/CommonModules/Склад/Ext" "$work/repos/tools"
printf 'Функция ОстатокТовара(Склад) Экспорт\n\tВозврат 1;\nКонецФункции\n' > "$work/repos/erp/CommonModules/Склад/Ext/Module.bsl"
printf '<MetaDataObject><Configuration><Properties><Name>Тест</Name></Properties></Configuration></MetaDataObject>\n' \
  > "$work/repos/erp/Configuration.xml"
printf 'def ship_order(number):\n    return number\n' > "$work/repos/tools/orders.py"
# Большая папка для `docker kill` посреди индексации.
mkdir -p "$work/repos/big"
python3 - "$work/repos/big" <<'EOF'
import sys
for n in range(6000):
    with open(f"{sys.argv[1]}/part_{n}.py", "w") as f:
        f.write("".join(f"def step_{n}_{k}(value):\n    return value + {k}\n\n" for k in range(40)))
EOF
cat > "$work/daemon.toml" <<'EOF'
[daemon]
http_host = "127.0.0.1"
http_port = 0
log_level = "info"
[[paths]]
path = "/repos/erp"
alias = "erp"
language = "bsl"
[[paths]]
path = "/repos/tools"
alias = "tools"
language = "python"
EOF
port=$(python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
cat > "$work/env" <<EOF
CODE_INDEX_IMAGE=$image
CODE_INDEX_CONFIG=$work/daemon.toml
REPOS_DIR=$work/repos
CODE_INDEX_LOCAL_PORT=$port
CODE_INDEX_NET=10.$((RANDOM % 100 + 100)).79
EOF

# Готовы ли все папки по словам самого демона и отвечает ли сервер.
wait_ready() {
  local count=$1
  for _ in $(seq 600); do
    if project exec -T code-index bsl-indexer daemon status --json 2> /dev/null | python3 -c '
import json, sys
paths = json.load(sys.stdin).get("paths", [])
sys.exit(0 if len(paths) == int(sys.argv[1]) and all(p.get("status") == "ready" for p in paths) else 1)' "$count" \
      && curl -s -o /dev/null "http://127.0.0.1:$port/cache-stats"; then return; fi
    sleep 0.2
  done
  fail "папки не готовы"
}

export PYTHONPATH=$here/proxy PYTHONDONTWRITEBYTECODE=1 PORT=$port
# mcp КОД: вызовы MCP по HTTP; в коде есть call(инструмент, ...) и raw(метод).
mcp() {
  python3 -c "
import json, os
from client import HEAD, ask
port = os.environ['PORT']
head = dict(HEAD)
def post(body):
    return ask('127.0.0.1', port, None, 'POST', '/mcp', head, json.dumps(body))
hello = {'protocolVersion': '2025-06-18', 'capabilities': {}, 'clientInfo': {'name': 'test', 'version': '0'}}
status, own, text = post({'jsonrpc': '2.0', 'id': 1, 'method': 'initialize', 'params': hello})
assert status == 200 and own and 'serverInfo' in text, (status, text)
head['Mcp-Session-Id'] = own
post({'jsonrpc': '2.0', 'method': 'notifications/initialized'})
def raw(method, params=None):
    status, _, text = post({'jsonrpc': '2.0', 'id': 2, 'method': method, 'params': params or {}})
    assert status == 200, (status, text)
    line = [line for line in text.splitlines() if '\"result\"' in line or '\"error\"' in line][-1]
    return line[len('data:'):].strip() if line.startswith('data:') else line
def call(tool, **arguments):
    return raw('tools/call', {'name': tool, 'arguments': arguments})
$1
"
}

# ---- Запуск: initialize, tools/list, поиск в 1С и в Python
project up -d --no-build > "$work/up.txt" 2>&1 || { cat "$work/up.txt"; fail "контейнер не запустился"; }
wait_ready 2
user=$(docker top "$(project ps -q code-index)" -eo pid,uid,args | awk 'NR > 1 && /bsl-indexer/ {print $2}' | sort -u)
[ -n "$user" ] && ! echo "$user" | grep -qx 0 || fail "процессы сервера от root: $user"
passed "процессы сервера от пользователя с UID $user"
mcp '
tools = json.loads(raw("tools/list"))["result"]["tools"]
assert len(tools) >= 20, len(tools)
answer = call("search_function", repo="erp", query="ОстатокТовара")
assert "ОстатокТовара" in answer and "Module.bsl" in answer, answer
answer = call("search_function", repo="tools", query="ship_order")
assert "orders.py" in answer, answer
' || fail "initialize, tools/list и поиск"
passed "initialize, tools/list, search_function по 1С и по Python"
first=$(mcp 'print(call("search_function", repo="erp", query="ОстатокТовара"))')

# ---- Только чтение: в репозиториях ничего не появилось, индексы в томе
[ ! -e "$work/repos/erp/.code-index" ] && [ ! -e "$work/repos/tools/.code-index" ] || fail "в репозитории появилась папка .code-index"
project exec -T code-index sh -c 'touch /repos/erp/x 2> /dev/null' && fail "репозиторий доступен на запись"
project exec -T code-index sh -c 'touch /usr/local/x 2> /dev/null' && fail "корень контейнера доступен на запись"
project exec -T code-index sh -c 'ls /data/indexes/%2Frepos%2Ferp/index.rattle /data/indexes/%2Frepos%2Ftools/index.rattle' > /dev/null \
  || fail "индексов нет в /data/indexes"
passed "репозитории и корень только для чтения, индексы в томе /data/indexes"

# ---- Правка файла на диске видна в ответе
printf '\nПроцедура ПровестиДокумент() Экспорт\nКонецПроцедуры\n' >> "$work/repos/erp/CommonModules/Склад/Ext/Module.bsl"
started=$(now)
seen=false
for _ in $(seq 300); do
  if mcp 'assert "ПровестиДокумент" in call("search_function", repo="erp", query="ПровестиДокумент")' 2> /dev/null; then seen=true; break; fi
  sleep 0.2
done
$seen || fail "правка файла не видна в ответе"
passed "правка файла видна в ответе через $(($(now) - started)) мс"
first=$(mcp 'print(call("search_function", repo="erp", query="ОстатокТовара"))')

# ---- docker stop и docker start: индекс не строится заново, ответы те же
stamp() { project exec -T code-index sh -c 'stat -c %Y.%i /data/indexes/%2Frepos%2Ferp/index.rattle /data/indexes/%2Frepos%2Ftools/index.rattle'; }
before=$(stamp)
started=$(now)
project stop -t 10 code-index > /dev/null 2>&1
took=$(($(now) - started))
[ "$took" -lt 5000 ] || fail "docker stop занял $took мс"
project start code-index > /dev/null 2>&1
wait_ready 2
[ "$(stamp)" = "$before" ] || fail "после перезапуска индекс построен заново"
again=$(mcp 'print(call("search_function", repo="erp", query="ОстатокТовара"))')
[ "$(echo "$again" | python3 -c 'import json,sys; print(json.dumps(json.loads(sys.stdin.read())["result"]))')" = \
  "$(echo "$first" | python3 -c 'import json,sys; print(json.dumps(json.loads(sys.stdin.read())["result"]))')" ] \
  || fail "после перезапуска другой ответ"
passed "docker stop за $took мс, после docker start индекс прежний, ответ тот же"

# ---- docker kill посреди индексации большой папки: после запуска всё на месте
cat >> "$work/daemon.toml" <<'EOF'
[[paths]]
path = "/repos/big"
alias = "big"
language = "python"
EOF
project exec -T code-index bsl-indexer daemon reload > /dev/null 2>&1 || true
killed=false
for _ in $(seq 300); do
  if project exec -T code-index bsl-indexer daemon status --json 2> /dev/null | grep -q '"status": *"\(initial_indexing\|indexing\)"'; then
    project kill code-index > /dev/null 2>&1
    killed=true
    break
  fi
  sleep 0.05
done
$killed || fail "индексация большой папки не застана"
project start code-index > /dev/null 2>&1
wait_ready 3
mcp '
answer = call("search_function", repo="big", query="step_5999_39")
assert "part_5999.py" in answer, answer
answer = call("search_function", repo="erp", query="ПровестиДокумент")
assert "ПровестиДокумент" in answer, answer
' || fail "после docker kill индекс не восстановился"
passed "docker kill посреди индексации: после запуска все три папки готовы и отвечают"

# ---- Чужой Origin и чужой Host получают отказ
body='{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}'
code=$(curl -s -o /dev/null -w '%{http_code}' -H 'Content-Type: application/json' -H 'Accept: application/json, text/event-stream' \
  -H 'Origin: http://evil.example' -d "$body" "http://127.0.0.1:$port/mcp")
[ "$code" = 403 ] || fail "чужой Origin получил $code"
code=$(curl -s -o /dev/null -w '%{http_code}' -H 'Content-Type: application/json' -H 'Accept: application/json, text/event-stream' \
  -H 'Host: evil.example' -d "$body" "http://127.0.0.1:$port/mcp")
[ "$code" = 403 ] || fail "чужой Host получил $code"
code=$(curl -s -o /dev/null -w '%{http_code}' -H 'Host: evil.example' "http://127.0.0.1:$port/cache-stats")
[ "$code" = 403 ] || fail "чужой Host на служебном адресе получил $code"
passed "чужой Origin и чужой Host получают 403"

# ---- Docker сам считает контейнер здоровым
for _ in $(seq 100); do
  health=$(docker inspect "$(project ps -q code-index)" --format '{{.State.Health.Status}}')
  [ "$health" = healthy ] && break
  sleep 1
done
[ "$health" = healthy ] || fail "HEALTHCHECK: $health"
passed "HEALTHCHECK: healthy"

echo "ВСЁ ПРОШЛО"
