#!/bin/sh
# Без имени и настоящего токена прокси не запускается: пустой токен пустил бы любого.
if [ -z "$CODE_INDEX_PUBLIC_NAME" ]; then
	echo "Задайте CODE_INDEX_PUBLIC_NAME: имя, по которому клиенты обращаются к серверу" >&2
	exit 1
fi
case "$CODE_INDEX_TOKEN" in
*[!A-Za-z0-9_-]*)
	echo "В CODE_INDEX_TOKEN допустимы латинские буквы, цифры, - и _" >&2
	exit 1
	;;
esac
if [ "${#CODE_INDEX_TOKEN}" -lt 32 ]; then
	echo "Задайте CODE_INDEX_TOKEN не короче 32 знаков, например: openssl rand -hex 32" >&2
	exit 1
fi
exec caddy run --config /etc/caddy/Caddyfile --adapter caddyfile
