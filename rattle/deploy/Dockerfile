# Порт code-index на Rattle в контейнере: демон-писатель и MCP по HTTP, как deploy/docker оригинала.
#
# Контекст сборки — корень репозитория, лишнее отсекает Dockerfile.dockerignore рядом.
#
#   docker build -f rattle/deploy/Dockerfile -t bsl-indexer:local .
#
# Второй вариант — с доказанной программой ci_mcp.o3 (её собирает rattle/scripts/prove.sh). Раскладка та же:
#
#   docker build -f rattle/deploy/Dockerfile --target proved --build-context program=ПАПКА_С_ci_mcp.o3 -t bsl-indexer:proved .
#
# В образе: программа под именем bsl-indexer, прежние entrypoint.sh и daemon.toml, git, обычный пользователь `indexer`
# (UID 10001), HEALTHCHECK. Изменяемое — только в томе /data: CODE_INDEX_HOME и индексы (CODE_INDEX_DATA_DIR), поэтому
# репозитории можно подключать только для чтения, а корень контейнера — запускать с read_only.
# Образ только для x86_64: путь библиотеки, нужной git, записан ниже целиком.

# ---- сборка обычным cargo. Внешних крейтов нет, сеть не нужна.
FROM rust:1.97-slim-trixie AS build
WORKDIR /src
COPY rattle/Cargo.toml rattle/Cargo.lock rattle/
COPY rattle/crates rattle/crates
# Отладочные сведения образу не нужны; поведение программы от них не зависит.
ENV CARGO_PROFILE_RELEASE_DEBUG=0 CARGO_PROFILE_RELEASE_STRIP=symbols
RUN cargo build --release --locked --manifest-path rattle/Cargo.toml -p ci_mcp \
 && cp rattle/target/release/ci_mcp /bsl-indexer

# ---- git той же версии Debian. Пакеты Debian ставить не нужно: файлы берутся из готового образа.
FROM buildpack-deps:trixie-scm AS git

# ---- общая часть обоих вариантов, без программы
FROM debian:trixie-slim AS base
COPY --from=git /usr/bin/git /usr/bin/git
COPY --from=git /usr/lib/git-core /usr/lib/git-core
COPY --from=git /usr/share/git-core /usr/share/git-core
COPY --from=git /usr/lib/x86_64-linux-gnu/libpcre2-8.so.0 /usr/lib/x86_64-linux-gnu/libpcre2-8.so.0
COPY deploy/docker/entrypoint.sh /usr/local/bin/bsl-indexer-entrypoint.sh
RUN git --version \
 && groupadd --gid 10001 indexer \
 && useradd --uid 10001 --gid 10001 --home-dir /data --no-create-home --shell /usr/sbin/nologin indexer \
 && mkdir -p /data/code-index-home /data/indexes \
 && chown -R indexer:indexer /data \
 # Репозитории в томах принадлежат другому пользователю; git отказал бы с «dubious ownership».
 && git config --system safe.directory '*'
ENV CODE_INDEX_HOME=/data/code-index-home \
    CODE_INDEX_DATA_DIR=/data/indexes \
    MCP_HTTP_HOST=0.0.0.0 \
    MCP_HTTP_PORT=9003
VOLUME ["/data"]
WORKDIR /data
USER indexer
EXPOSE 9003
# Жив ли сервер: /cache-stats отвечает сразу и ничего не меняет. curl в образе нет, запрос пишет bash.
HEALTHCHECK --interval=15s --timeout=5s --start-period=60s --retries=3 CMD ["bash", "-c", \
  "exec 3<>/dev/tcp/127.0.0.1/${MCP_HTTP_PORT} && printf 'GET /cache-stats HTTP/1.1\\r\\nHost: 127.0.0.1\\r\\nConnection: close\\r\\n\\r\\n' >&3 && head -c 12 <&3 | grep -q ' 200'"]
ENTRYPOINT ["bash", "/usr/local/bin/bsl-indexer-entrypoint.sh"]

# ---- с доказанной программой
FROM base AS proved
COPY --from=program --chmod=755 ci_mcp.o3 /usr/local/bin/bsl-indexer

# ---- обычная сборка: вариант по умолчанию
FROM base AS image
COPY --from=build --chmod=755 /bsl-indexer /usr/local/bin/bsl-indexer
