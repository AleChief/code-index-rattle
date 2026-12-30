#!/bin/bash
# Работает ли программа с файлами из deploy/ без правок: запуск как в контейнере и админ-панель.
#
#   rattle/scripts/deployment.sh ПРОГРАММА
#
# Программа подходит любая: ci_mcp или bsl-indexer.
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
program=$(realpath "$1")
work=$(mktemp -d)
container='' panel=''
finish() {
  [ -z "$panel" ] || kill "$panel" 2>/dev/null || true
  # Отдельная группа процессов: демон, serve и сам сценарий. В контейнере остатки убирает Docker:
  # из-за `set -e` entrypoint.sh выходит раньше своего `kill`.
  [ -z "$container" ] || kill -- "-$container" 2>/dev/null || true
  rm -rf "$work"
}
trap finish EXIT

mkdir "$work/bin" "$work/home" "$work/repos" "$work/repos/cf"
cp "$program" "$work/bin/bsl-indexer"
export PATH="$work/bin:$PATH" CODE_INDEX_HOME="$work/home" MCP_HTTP_HOST=127.0.0.1
export PYTHONDONTWRITEBYTECODE=1
free_port() { python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])'; }
MCP_HTTP_PORT=$(free_port) && export MCP_HTTP_PORT

# Папка та же, что в deploy/docker/daemon.toml, но не из корня диска.
sed "s|/repos/|$work/repos/|" "$root/deploy/docker/daemon.toml" > "$work/home/daemon.toml"
printf 'Процедура Проверка() Экспорт\n\tСообщить("Готово");\nКонецПроцедуры\n' > "$work/repos/cf/Module.bsl"

setsid bash "$root/deploy/docker/entrypoint.sh" > "$work/container.txt" 2>&1 &
container=$!
is_ready() {
  bsl-indexer daemon status --json 2>/dev/null | python3 -c '
import json, sys
paths = json.load(sys.stdin)["paths"]
sys.exit(not paths or any(path["status"] != "ready" for path in paths))' 2>/dev/null \
    && python3 -c 'import socket, sys; socket.create_connection(("127.0.0.1", int(sys.argv[1])), 1)' "$MCP_HTTP_PORT" 2>/dev/null
}
for _ in $(seq 300); do is_ready && break; sleep 0.1; done
is_ready || { echo "Не запустилось:"; cat "$work/container.txt"; exit 1; }

ADMIN_PORT=$(free_port) && export ADMIN_PORT
export ADMIN_HOST=127.0.0.1 ADMIN_REPOS_ROOT="$work/repos" ADMIN_MCP_URL="http://127.0.0.1:$MCP_HTTP_PORT/mcp"
python3 "$root/deploy/admin-panel/app.py" > "$work/panel.txt" 2>&1 &
panel=$!

python3 - <<'PY'
import json, os, time, urllib.request

url = f"http://127.0.0.1:{os.environ['ADMIN_PORT']}/api/overview"
for attempt in range(100):
    try:
        with urllib.request.urlopen(url, timeout=5) as reply:
            seen = json.load(reply)
        break
    except OSError:
        time.sleep(0.1)
else:
    raise SystemExit("админ-панель не отвечает")
states = [(repo["alias"], repo["status"]) for repo in seen["repos"]]
assert seen["daemon"]["status"] == "running" and states == [("cf", "ready")], seen
print("Админ-панель видит демон и базу:", states)
PY

# Гибель одного процесса должна остановить контейнер: это условие restart policy.
kill -9 "$(pgrep -g "$container" -f 'bsl-indexer serve' | head -1)"
for _ in $(seq 100); do kill -0 "$container" 2>/dev/null || break; sleep 0.1; done
if kill -0 "$container" 2>/dev/null; then echo "Контейнер не остановился после гибели serve"; exit 1; fi
echo "Запуск как в контейнере и остановка при сбое работают."
