# TLS и токен для порта

Порт говорит только по http. Когда нужен доступ по сети, рядом ставится прокси (Caddy): он принимает https с токеном от клиентов и сам
ходит по https к модели для `enrich` и к соседним узлам.

## Запуск

Образ порта собирается из `rattle/deploy/Dockerfile` (`up --build`, контекст - корень репозитория). Готовый образ с той же раскладкой
называется в `CODE_INDEX_IMAGE`, иначе берётся `bsl-indexer:local`.

```bash
cd rattle/deploy
cat > .env <<EOF
CODE_INDEX_PUBLIC_NAME=code.example.com
CODE_INDEX_TOKEN=$(openssl rand -hex 32)
CODE_INDEX_TLS=internal
REPOS_DIR=/srv/repos
CODE_INDEX_CONFIG=/srv/code-index/daemon.toml
EOF
chmod 600 .env
docker compose --profile proxy up -d --build
```

| Переменная | Что значит |
|---|---|
| `CODE_INDEX_PUBLIC_NAME` | имя, по которому обращаются клиенты; остальные имена сервер отклоняет |
| `CODE_INDEX_TOKEN` | не короче 32 знаков: латинские буквы, цифры, `-`, `_` |
| `CODE_INDEX_TLS` | `internal` - свой центр сертификатов; почта - сертификат Let's Encrypt, нужен порт 443 из интернета; `/data/имя.crt /data/имя.key` - готовые файлы в томе `certificates` |
| `CODE_INDEX_PUBLIC_PORT` | порт или `адрес:порт` снаружи, иначе 443 на всех адресах |
| `CODE_INDEX_LOCAL_PORT` | порт без TLS и токена, только на `127.0.0.1`, иначе 9003 |
| `CODE_INDEX_NET` | первые три числа внутренней сети, иначе `172.30.77` |
| `NODE_TOKEN` | токен соседнего узла |
| `CODE_INDEX_ALLOWED_ORIGINS` | у самого сервера: чужие сайты, страницам которых можно к нему обращаться; в compose не задана |

Клиент: адрес `https://code.example.com/mcp` и заголовок `Authorization: Bearer ТОКЕН`. Если центр сертификатов свой, клиенту нужен его корень:

```bash
docker compose --profile proxy cp proxy:/data/caddy/pki/authorities/local/root.crt .
```

Без верного токена ответ 401. Наружу видны только `/mcp` и `/federate/*`, остальные адреса дают 404.

## Модель для `enrich` по https

1. `cp proxy/outgoing/model.caddy.example proxy/outgoing/model.caddy`, вписать адрес модели.
2. В `daemon.toml`: `url = "http://proxy:8090/…"`, путь тот же, что у модели.
3. Индекс пишет кто-то один, поэтому демон на это время останавливается:

```bash
docker compose --profile proxy up -d --force-recreate proxy
docker compose stop code-index
docker compose run --rm --no-deps --entrypoint bsl-indexer code-index enrich --path /repos/erp            # сколько процедур
docker compose run --rm --no-deps --entrypoint bsl-indexer code-index enrich --path /repos/erp --confirm  # отправить модели
docker compose start code-index
```

Ключ модели порт берёт из переменной, названной в `api_key_env`; её нужно передать в `run` ключом `-e`.

## Федерация по https

1. `cp proxy/outgoing/node.caddy.example proxy/outgoing/node.caddy`, вписать адрес соседа, его токен - в `NODE_TOKEN`.
2. В `serve.toml` свой адрес - `172.30.77.3`, а репозитории соседа записаны адресом прокси `172.30.77.2` и портом из `node.caddy`.
   Файл у каждого узла свой: одинаковым на всех, как без прокси, он быть не может.
3. В `docker-compose.yml` раскомментировать строку с `serve.toml`.

`[me].token` в `serve.toml` ничего не защищает: порт, как и оригинал, его читает, но не проверяет. Токен узла - `CODE_INDEX_TOKEN` у прокси.

С `serve.toml` сервер отвечает только адресам из него, поэтому порт на `127.0.0.1` самого компьютера даёт 403: и там нужен прокси.

## Проверка

`proxy/test.sh ПРОГРАММА` поднимает два узла со своими центрами сертификатов и проверяет токен, TLS, чужие `Origin` и `Host`, федерацию
и `enrich` через прокси, остановку в покое и посреди индексации. Возвращает 0 или 1, занимает около 35 секунд. Не проверялось: Let's Encrypt.
