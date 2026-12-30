# Порт как служба systemd

Программа называется `bsl-indexer`, как у оригинала; это файл `ci_mcp` из сборки порта.

```bash
sudo useradd --system --home-dir /var/lib/code-index code-index
sudo install -m 755 ci_mcp /usr/local/bin/bsl-indexer
sudo install -m 644 bsl-indexer-daemon.service bsl-indexer-serve.service /etc/systemd/system/
sudo install -d -o code-index -g code-index /var/lib/code-index
sudo install -m 644 -o code-index -g code-index daemon.toml /var/lib/code-index/
sudo systemctl daemon-reload
sudo systemctl enable --now bsl-indexer-daemon bsl-indexer-serve
```

- `daemon.toml` - обычный, пример в `deploy/docker/daemon.toml`. Папки из него пользователь `code-index` должен только читать: индексы
  лежат в `/var/lib/code-index/indexes` (переменная `CODE_INDEX_DATA_DIR`), по папке на репозиторий. Писать служба может только в
  `/var/lib/code-index` (`ProtectSystem=strict`).
- Состояние: `CODE_INDEX_HOME=/var/lib/code-index bsl-indexer daemon status`. Журнал: `journalctl -u bsl-indexer-daemon`.
- `systemctl stop` останавливает сразу. Правки, сделанные без демона, он находит при следующем запуске.
- `bsl-indexer daemon start` службу не заменяет: порт не запускает другие процессы (в std Rattle этого нет) и только подсказывает команду.
- Живая проверка: `rattle/deploy/systemd/test-systemd.sh` ставит службы по этим шагам в контейнер с systemd (`--privileged`) и проверяет
  запуск, ответ, правку, перезапуск, `kill -KILL` демона и отказ записи в репозиторий. Прошла 29.12.2026 с программой cargo и с
  доказанной `ci_mcp.o3` (образ `jrei/systemd-debian:12`, cgroup v1).
