#!/bin/bash
# Проверка docker-compose.yml с профилем `proxy` на двух узлах: TLS, токен, исходящие соединения, остановка.
#
#   rattle/deploy/proxy/test.sh ПРОГРАММА
#
# ПРОГРАММА - собранный порт (ci_mcp). Образ для проверки собирается здесь же и потом удаляется. Возвращает 0 или 1.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
deploy=$(cd "$here/.." && pwd)
root=$(cd "$deploy/../.." && pwd)
program=$(realpath "$1")
work=$(mktemp -d)
image=code-index-proxy-test:$$
mark=citest$$
token_a=$(openssl rand -hex 32)
token_b=$(openssl rand -hex 32)

# node ИМЯ ДОВОД...: docker compose одного из узлов.
node() {
  local name=$1; shift
  docker compose --env-file "$work/$name.env" -p "$mark-$name" -f "$deploy/docker-compose.yml" -f "$work/$name.yml" --profile proxy "$@"
}
finish() {
  local code=$?
  if [ $code -ne 0 ]; then
    for name in a b; do echo "--- журнал узла $name"; node "$name" logs --tail 25 2>&1 || true; done
  fi
  for name in a b; do node "$name" down -v -t 1 > /dev/null 2>&1 || true; done
  docker network rm "$mark" > /dev/null 2>&1 || true
  docker image rm -f "$image" > /dev/null 2>&1 || true
  rm -rf "${work:?}"
}
trap finish EXIT
fail() { echo "НЕ ПРОШЛО: $*"; exit 1; }
passed() { echo "прошло: $*"; }
now() { echo $(($(date +%s%N) / 1000000)); }

# ---- Образ: та же раскладка, что у deploy/docker/Dockerfile
mkdir "$work/image"
cp "$program" "$work/image/bsl-indexer"
cp "$root/deploy/docker/entrypoint.sh" "$work/image/"
cat > "$work/image/Dockerfile" <<'EOF'
FROM debian:trixie-slim
COPY bsl-indexer entrypoint.sh /usr/local/bin/
ENTRYPOINT ["bash", "/usr/local/bin/entrypoint.sh"]
EOF
docker build -q -t "$image" "$work/image" > /dev/null

# ---- Два узла: у `a` база 1С, у `b` папка на Python. Модель для enrich изображает прокси узла `b`.
mkdir -p "$work"/{a,b}/outgoing "$work/a/repos/erp/CommonModules/Склад/Ext" "$work/b/repos/tools"
printf 'Функция ОстатокТовара(Склад) Экспорт\n\tВозврат 1;\nКонецФункции\n' > "$work/a/repos/erp/CommonModules/Склад/Ext/Module.bsl"
printf '<MetaDataObject><Configuration><Properties><Name>Тест</Name></Properties></Configuration></MetaDataObject>\n' > "$work/a/repos/erp/Configuration.xml"
printf 'def ship_order(number):\n    return number\n' > "$work/b/repos/tools/orders.py"

port() { python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])'; }
public_a=$(port) local_a=$(port) public_b=$(port) local_b=$(port)

# describe УЗЕЛ СЕТЬ ТОКЕН ТОКЕН_СОСЕДА ПСЕВДОНИМ ЯЗЫК ПОРТ_СНАРУЖИ ПОРТ_МЕСТНЫЙ
describe() {
  local dir=$work/$1
  cat > "$dir.env" <<EOF
CODE_INDEX_IMAGE=$image
CODE_INDEX_PUBLIC_NAME=node-$1.test
CODE_INDEX_TOKEN=$3
NODE_TOKEN=$4
CODE_INDEX_NET=$2
CODE_INDEX_PUBLIC_PORT=127.0.0.1:$7
CODE_INDEX_LOCAL_PORT=$8
CODE_INDEX_OUTGOING=$dir/outgoing
CODE_INDEX_CONFIG=$dir/daemon.toml
REPOS_DIR=$dir/repos
EOF
  cat > "$dir/daemon.toml" <<EOF
[daemon]
http_host = "127.0.0.1"
http_port = 0
[[paths]]
path = "/repos/$5"
alias = "$5"
language = "$6"
[enrichment]
enabled = true
url = "http://proxy:8090/v1/chat/completions"
model = "test"
EOF
  # Свой репозиторий - по своему адресу, соседний - по адресу прокси.
  local erp=("$2.3" 9003) tools=("$2.3" 9003)
  if [ "$1" = a ]; then tools=("$2.2" 8091); else erp=("$2.2" 8091); fi
  cat > "$dir/serve.toml" <<EOF
[me]
ip = "$2.3"
[[paths]]
alias = "erp"
ip = "${erp[0]}"
port = ${erp[1]}
[[paths]]
alias = "tools"
ip = "${tools[0]}"
port = ${tools[1]}
EOF
  cat > "$dir.yml" <<EOF
services:
  code-index:
    volumes: ["$dir/serve.toml:/data/code-index-home/serve.toml:ro"]
  proxy:
    networks:
      between: {aliases: [node-$1.test, model-$1.test]}
networks:
  between: {external: true, name: $mark}
EOF
}
# Подсети не должны совпасть с теми, что на машине уже есть.
describe a "10.$((RANDOM % 100 + 100)).77" "$token_a" "$token_b" erp bsl "$public_a" "$local_a"
describe b "10.$((RANDOM % 50 + 201)).78" "$token_b" "$token_a" tools python "$public_b" "$local_b"

# ---- Прокси без токена не запускается
docker network create "$mark" > /dev/null
if node a run --rm --no-deps -T -e CODE_INDEX_TOKEN= proxy > "$work/refusal.txt" 2>&1; then fail "прокси запустился без токена"; fi
grep -q "Задайте CODE_INDEX_TOKEN" "$work/refusal.txt" || { cat "$work/refusal.txt"; fail "нет объяснения про токен"; }
passed "без токена прокси не запускается"

# ---- Первый запуск создаёт у каждого узла свой центр сертификатов, соседу передаётся его корень
certificate() {
  node "$1" cp proxy:/data/caddy/pki/authorities/local/root.crt "$work/$1-root.crt" > /dev/null 2>&1 && [ -s "$work/$1-root.crt" ]
}
for name in a b; do
  node "$name" up -d > "$work/up.txt" 2>&1 || { cat "$work/up.txt"; fail "узел $name не запустился"; }
  for _ in $(seq 100); do if certificate "$name"; then break; fi; sleep 0.1; done
  certificate "$name" || fail "узел $name не создал центр сертификатов"
done
cp "$work/b-root.crt" "$work/a/outgoing/node-root.crt"
cp "$work/a-root.crt" "$work/b/outgoing/node-root.crt"

# upstream ПОРТ ИМЯ [СТРОКА]: исходящее соединение, как в outgoing/node.caddy.example.
upstream() {
  cat <<EOF
:$1 {
	reverse_proxy https://$2:8443 {
		${3:-}
		transport http {
			tls_trust_pool file /etc/caddy/outgoing/node-root.crt
		}
	}
}
EOF
}
# shellcheck disable=SC2016
with_token='header_up Authorization "Bearer {$NODE_TOKEN}"'
{ upstream 8091 node-b.test "$with_token"; upstream 8090 model-b.test; } > "$work/a/outgoing/test.caddy"
upstream 8091 node-a.test "$with_token" > "$work/b/outgoing/test.caddy"
cat > "$work/b/outgoing/model.caddy" <<'EOF'
model-b.test {
	tls internal
	header Content-Type application/json
	respond `{"choices":[{"message":{"role":"assistant","content":"резерв, отгрузка"}}]}` 200
}
EOF
for name in a b; do
  node "$name" up -d --force-recreate --no-deps proxy > "$work/up.txt" 2>&1 || { cat "$work/up.txt"; fail "прокси узла $name"; }
done

wait_ready() {
  for _ in $(seq 150); do
    if node "$1" exec -T code-index bsl-indexer daemon status --json 2> /dev/null | grep -q '"status": *"ready"' \
      && curl -s -o /dev/null "http://127.0.0.1:$2/"; then return; fi
    sleep 0.2
  done
  fail "узел $1 не готов"
}
wait_ready a "$local_a"
wait_ready b "$local_b"

export PYTHONPATH=$here PYTHONDONTWRITEBYTECODE=1
export PUBLIC_A=$public_a LOCAL_A=$local_a TOKEN_A=$token_a ROOT_A=$work/a-root.crt

python3 - <<'PY'
import os, ssl, time
from client import HEAD, ask, session
name, port, token, root = "node-a.test", os.environ["PUBLIC_A"], os.environ["TOKEN_A"], os.environ["ROOT_A"]
for _ in range(100):
    try: ask(name, port, root, "GET", "/", {}); break
    except OSError: time.sleep(0.1)
good = dict(HEAD, Authorization=f"Bearer {token}")
for words, headers in [("без токена", HEAD), ("чужой токен", dict(HEAD, Authorization="Bearer " + "0" * 64)),
                       ("пустой токен", dict(HEAD, Authorization="Bearer ")), ("часть токена", dict(HEAD, Authorization=f"Bearer {token[:-1]}"))]:
    for path in ("/mcp", "/federate/read_file", "/reload"):
        status, _, text = ask(name, port, root, "POST", path, headers, "{}")
        assert status == 401, (words, path, status, text)
print("прошло: без верного токена ответ 401")
for path in ("/reload", "/mark-dirty", "/invalidate", "/dedup-reset", "/cache-stats", "/"):
    status, _, text = ask(name, port, root, "POST", path, good, "{}")
    assert status == 404, (path, status, text)
print("прошло: служебные адреса наружу не видны")
status, _, text = ask(name, port, root, "POST", "/mcp", dict(good, Origin="https://evil.example"), "{}")
assert status == 403, (status, text)
status, _, text = ask(name, os.environ["LOCAL_A"], None, "POST", "/mcp", dict(HEAD, Host="evil.example"), "{}")
assert status == 403, (status, text)
print("прошло: чужие Origin и Host получают отказ")
status, _, text = ask(name, port, None, "POST", "/mcp", good, "{}")
assert status == 400, (status, text)
try: ask("other.test", port, root, "POST", "/mcp", good, "{}")
except ssl.SSLError: pass
else: raise SystemExit("НЕ ПРОШЛО: сертификат подошёл к чужому имени")
print("прошло: без TLS и под чужим именем не отвечает")
call = session(name, port, root, token)
answer = call("search_function", repo="erp", query="ОстатокТовара")
assert "CommonModules/Склад/Ext/Module.bsl" in answer, answer
print("прошло: инструмент отвечает через TLS с токеном")
answer = call("search_function", repo="tools", query="ship_order")
assert "orders.py" in answer, answer
print("прошло: репозиторий соседнего узла виден через два прокси")
PY

# Индекс пишет кто-то один, поэтому на время `enrich` демон останавливается.
node a stop code-index > /dev/null 2>&1
node a run --rm --no-deps -T --entrypoint bsl-indexer code-index enrich --path /repos/erp --confirm > "$work/enrich.txt" 2>&1 \
  || { cat "$work/enrich.txt"; fail "enrich"; }
node a start code-index > /dev/null 2>&1
wait_ready a "$local_a"
# found СЛОВО: `search_terms` узла `a` находит функцию по слову от модели.
found() {
  WORD=$1 python3 - <<'PY'
import os, time
from client import session
call = session("node-a.test", os.environ["PUBLIC_A"], os.environ["ROOT_A"], os.environ["TOKEN_A"])
for _ in range(50):
    answer = call("search_terms", repo="erp", query=os.environ["WORD"])
    if "ОстатокТовара" in answer: break
    time.sleep(0.2)
else: raise SystemExit("НЕ ПРОШЛО: слова модели не нашлись: " + answer)
PY
}
found отгрузка
passed "enrich получил слова от модели по https"

# ---- Остановка
# Индексы лежат в томе контейнера (CODE_INDEX_DATA_DIR), репозиторий подключён только для чтения.
stamp() { node a exec -T code-index stat -c '%i %Y %s' /data/indexes/%2Frepos%2Ferp/index.rattle; }
before=$(stamp)
began=$(now); node a stop code-index > /dev/null 2>&1; took=$(($(now) - began))
[ "$took" -lt 5000 ] || fail "остановка заняла $took мс"
node a start code-index > /dev/null 2>&1
wait_ready a "$local_a"
[ "$before" = "$(stamp)" ] || fail "после остановки индекс построен заново"
found отгрузка
passed "docker stop занял $took мс, после docker start индекс прежний и ответы те же"

# ---- Остановка посреди индексации
# Сценарий в контейнере ждёт, когда демон примется за новые файлы.
# shellcheck disable=SC2016
watcher='for _ in $(seq 3000); do state=$(bsl-indexer daemon status --json | grep -o "\"status\": *\"[a-z_]*\""); case "$state" in *indexing*) echo "$state"; exit 0 ;; esac; done; exit 1'
node a exec -T code-index bash -c "$watcher" > "$work/state.txt" 2>&1 &
watching=$!
python3 - "$work/a/repos/erp" <<'PY'
import os, sys
for number in range(6000):
    folder = f"{sys.argv[1]}/CommonModules/Общий{number}/Ext"; os.makedirs(folder)
    with open(f"{folder}/Module.bsl", "w", encoding="utf-8") as out:
        out.write("".join(f"Процедура П{number}_{at}() Экспорт\n\tП{number}_{at + 1}();\nКонецПроцедуры\n" for at in range(60)))
PY
wait "$watching" || { cat "$work/state.txt"; fail "не удалось застать индексацию"; }
state=$(tail -1 "$work/state.txt")
began=$(now); node a stop code-index > /dev/null 2>&1; took=$(($(now) - began))
[ "$took" -lt 5000 ] || fail "остановка посреди индексации заняла $took мс"
node a start code-index > /dev/null 2>&1
wait_ready a "$local_a"
python3 - <<'PY'
import os, time
from client import session
call = session("node-a.test", os.environ["PUBLIC_A"], os.environ["ROOT_A"], os.environ["TOKEN_A"])
for _ in range(100):
    answer = call("get_function", repo="erp", name="П5999_19")
    if "Общий5999" in answer: break
    time.sleep(0.3)
else: raise SystemExit("НЕ ПРОШЛО: последний файл не попал в индекс: " + answer[:500])
assert "Общий0/" in call("get_function", repo="erp", name="П0_0")
PY
found отгрузка
passed "остановка посреди индексации ($state) заняла $took мс, после запуска индекс достроен"
echo "ИТОГ: всё прошло"
