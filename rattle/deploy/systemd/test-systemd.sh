#!/bin/bash
# Живая проверка служб systemd: ставит их, как написано в README.md, в контейнер с systemd. Возвращает 0 или 1.
#
#   rattle/deploy/systemd/test-systemd.sh [ПРОГРАММА]      по умолчанию rattle/target/release/ci_mcp
#
# Нужны Docker (контейнер запускается с --privileged: так systemd работает внутри), python3, sudo и nsenter.
# Образ jrei/systemd-debian:12 берётся с Docker Hub. Программа должна работать с glibc 2.36.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
program=$(realpath "${1:-$root/rattle/target/release/ci_mcp}")
image=jrei/systemd-debian:12
box=citest-systemd-$$
work=$(mktemp -d)
finish() {
  local code=$?
  if [ $code -ne 0 ]; then
    echo "--- журнал служб"
    docker exec "$box" journalctl -u bsl-indexer-daemon -u bsl-indexer-serve --no-pager -n 40 2>&1 || true
  fi
  docker rm -f "$box" > /dev/null 2>&1 || true
  rm -rf "${work:?}"
}
trap finish EXIT
fail() { echo "НЕ ПРОШЛО: $*"; exit 1; }
passed() { echo "прошло: $*"; }
now() { echo $(($(date +%s%N) / 1000000)); }
inside() { docker exec "$box" "$@"; }

# ---- Файлы служб проходят systemd-analyze verify (здесь и внутри)
for unit in "$here"/*.service; do
  # Программа должна стоять по пути из ExecStart, иначе verify справедливо жалуется.
  out=$(systemd-analyze verify "$unit" 2>&1) || fail "systemd-analyze verify $(basename "$unit"): $out"
  [ -z "$out" ] || fail "systemd-analyze verify $(basename "$unit"): $out"
done
passed "systemd-analyze verify: замечаний нет"

# ---- Контейнер с systemd
docker run -d --name "$box" --privileged --cgroupns=host -v /sys/fs/cgroup:/sys/fs/cgroup:rw \
  --tmpfs /run --tmpfs /run/lock "$image" > /dev/null || fail "контейнер с systemd не запустился"
for _ in $(seq 100); do
  state=$(inside systemctl is-system-running 2> /dev/null || true)
  case "$state" in running|degraded) break ;; esac
  sleep 0.3
done
case "$state" in running|degraded) ;; *) fail "systemd не поднялся: $state" ;; esac
passed "systemd в контейнере работает ($state)"

# ---- Репозиторий принадлежит root: службе он доступен только для чтения
mkdir -p "$work/erp/CommonModules/Склад/Ext"
printf 'Функция ОстатокТовара(Склад) Экспорт\n\tВозврат 1;\nКонецФункции\n' > "$work/erp/CommonModules/Склад/Ext/Module.bsl"
printf '<MetaDataObject><Configuration><Properties><Name>Тест</Name></Properties></Configuration></MetaDataObject>\n' \
  > "$work/erp/Configuration.xml"
cat > "$work/daemon.toml" <<'EOF'
[daemon]
http_host = "127.0.0.1"
http_port = 0
log_level = "info"
[[paths]]
path = "/srv/repos/erp"
alias = "erp"
language = "bsl"
EOF
inside mkdir -p /srv/repos
docker cp "$work/erp" "$box:/srv/repos/erp"
inside chown -R root:root /srv/repos
inside chmod -R go-w /srv/repos

# ---- Установка по README.md
docker cp "$program" "$box:/tmp/ci_mcp"
docker cp "$work/daemon.toml" "$box:/tmp/daemon.toml"
for unit in "$here"/*.service; do docker cp "$unit" "$box:/tmp/"; done
inside sh -c '
useradd --system --home-dir /var/lib/code-index code-index
install -m 755 /tmp/ci_mcp /usr/local/bin/bsl-indexer
install -m 644 /tmp/bsl-indexer-daemon.service /tmp/bsl-indexer-serve.service /etc/systemd/system/
install -d -o code-index -g code-index /var/lib/code-index
install -m 644 -o code-index -g code-index /tmp/daemon.toml /var/lib/code-index/
systemctl daemon-reload
systemctl enable --now bsl-indexer-daemon bsl-indexer-serve' > /dev/null 2>&1 || fail "службы не установились"
out=$(inside systemd-analyze verify /etc/systemd/system/bsl-indexer-daemon.service /etc/systemd/system/bsl-indexer-serve.service 2>&1 || true)
[ -z "$out" ] || fail "systemd-analyze verify в контейнере: $out"
passed "службы установлены по README.md, verify в контейнере без замечаний"

index=/var/lib/code-index/indexes/%2Fsrv%2Frepos%2Ferp/index.rattle
wait_ready() {
  for _ in $(seq 300); do
    if inside systemctl is-active -q bsl-indexer-daemon bsl-indexer-serve \
      && inside test -f "$index" \
      && inside runuser -u code-index -- env CODE_INDEX_HOME=/var/lib/code-index CODE_INDEX_DATA_DIR=/var/lib/code-index/indexes \
        bsl-indexer daemon status --json 2> /dev/null | python3 -c '
import json, sys
paths = json.load(sys.stdin).get("paths", [])
sys.exit(0 if paths and all(p.get("status") == "ready" for p in paths) else 1)'; then return; fi
    sleep 0.2
  done
  fail "службы не готовы"
}
wait_ready
# В образе нет ps (procps), поэтому владельцев процессов bsl-indexer читаем из /proc.
users=$(inside sh -c 'for d in /proc/[0-9]*; do [ "$(cat "$d/comm" 2> /dev/null)" = bsl-indexer ] && stat -c %U "$d"; done; true' | sort -u)
[ "$users" = code-index ] || fail "процессы служб от пользователя: $users"
passed "обе службы активны, процессы от code-index, индекс в $index"

# ---- MCP по HTTP на 127.0.0.1 контейнера (через его сетевое пространство)
pid=$(docker inspect -f '{{.State.Pid}}' "$box")
mcp() {
  sudo nsenter -t "$pid" -n env PYTHONPATH="$here/../proxy" PYTHONDONTWRITEBYTECODE=1 python3 -c "
import json
from client import HEAD, ask
head = dict(HEAD)
def post(body):
    return ask('127.0.0.1', 9003, None, 'POST', '/mcp', head, json.dumps(body))
hello = {'protocolVersion': '2025-06-18', 'capabilities': {}, 'clientInfo': {'name': 'test', 'version': '0'}}
status, own, text = post({'jsonrpc': '2.0', 'id': 1, 'method': 'initialize', 'params': hello})
assert status == 200 and own and 'serverInfo' in text, (status, text)
head['Mcp-Session-Id'] = own
post({'jsonrpc': '2.0', 'method': 'notifications/initialized'})
def call(tool, **arguments):
    status, _, text = post({'jsonrpc': '2.0', 'id': 2, 'method': 'tools/call', 'params': {'name': tool, 'arguments': arguments}})
    assert status == 200, (status, text)
    line = [line for line in text.splitlines() if '\"result\"' in line or '\"error\"' in line][-1]
    return line[len('data:'):].strip() if line.startswith('data:') else line
$1
"
}
mcp '
answer = call("search_function", repo="erp", query="ОстатокТовара")
assert "ОстатокТовара" in answer, answer
' || fail "search_function не нашёл функцию"
passed "initialize и search_function отвечают"
inside test ! -e /srv/repos/erp/.code-index || fail "в репозитории появилась папка .code-index"
inside runuser -u code-index -- touch /srv/repos/erp/x 2> /dev/null && fail "репозиторий доступен службе на запись"
passed "репозиторий только для чтения, в нём ничего не появилось"

# ---- Правка файла видна в ответе
inside sh -c "printf '\nПроцедура ПровестиДокумент() Экспорт\nКонецПроцедуры\n' >> '/srv/repos/erp/CommonModules/Склад/Ext/Module.bsl'"
started=$(now)
seen=false
for _ in $(seq 150); do
  if mcp 'assert "ПровестиДокумент" in call("search_function", repo="erp", query="ПровестиДокумент")' 2> /dev/null; then seen=true; break; fi
  sleep 0.1
done
$seen || fail "правка файла не видна"
passed "правка видна через $(($(now) - started)) мс"

# ---- systemctl restart: индекс прежний, ответ тот же
first=$(mcp 'print(call("search_function", repo="erp", query="ОстатокТовара"))')
before=$(inside stat -c '%i %Y %s' "$index")
started=$(now)
inside systemctl stop bsl-indexer-serve bsl-indexer-daemon
took=$(($(now) - started))
[ "$took" -lt 5000 ] || fail "systemctl stop занял $took мс"
inside systemctl start bsl-indexer-daemon bsl-indexer-serve
wait_ready
[ "$before" = "$(inside stat -c '%i %Y %s' "$index")" ] || fail "после перезапуска индекс построен заново"
again=$(mcp 'print(call("search_function", repo="erp", query="ОстатокТовара"))')
[ "$(echo "$again" | python3 -c 'import json,sys; print(json.dumps(json.loads(sys.stdin.read())["result"]))')" = \
  "$(echo "$first" | python3 -c 'import json,sys; print(json.dumps(json.loads(sys.stdin.read())["result"]))')" ] \
  || fail "после перезапуска другой ответ"
passed "systemctl stop за $took мс, после start индекс прежний, ответ тот же"

# ---- Демон убит сигналом KILL: systemd поднимает его сам (Restart=on-failure)
old=$(inside systemctl show -p MainPID --value bsl-indexer-daemon)
inside sh -c "kill -KILL $old" # отдельной программы kill в образе нет
for _ in $(seq 100); do
  new=$(inside systemctl show -p MainPID --value bsl-indexer-daemon)
  [ "$new" != 0 ] && [ "$new" != "$old" ] && break
  sleep 0.2
done
[ "$new" != 0 ] && [ "$new" != "$old" ] || fail "systemd не перезапустил демон"
wait_ready
mcp 'assert "ПровестиДокумент" in call("search_function", repo="erp", query="ПровестиДокумент")' \
  || fail "после перезапуска демона нет ответа"
passed "после kill -KILL systemd перезапустил демон, ответы на месте"

echo "ИТОГ: всё прошло"
