#!/bin/bash
# servers.sh up РАБОЧАЯ_ПАПКА ПРОГРАММА_ОРИГИНАЛА — демон, сервер всех репозиториев (18731) и одного (18732).
# servers.sh down РАБОЧАЯ_ПАПКА — останавливает только их.
set -u
W=$(cd "$2" && pwd)
if [ "$1" = down ]; then
    for name in serve_all serve_one daemon; do
        [ -f "$W/logs/$name.pid" ] && kill "$(cat "$W/logs/$name.pid")"
        rm -f "$W/logs/$name.pid"
    done
    exit
fi
export CODE_INDEX_HOME=$W/home HOME=$W/home
start() {
    nohup "${@:2}" >"$W/logs/$1.log" 2>&1 &
    echo $! >"$W/logs/$1.pid"
}
start daemon "$3" daemon run
sleep 4
start serve_all "$3" serve --config "$W/home/daemon.toml" --transport http --host 127.0.0.1 --port 18731
start serve_one "$3" serve --config "$W/home/one.toml" --transport http --host 127.0.0.1 --port 18732
sleep 3
