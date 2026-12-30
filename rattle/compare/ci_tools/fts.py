"""Случайные запросы полнотекстового поиска: принят или с какой ошибкой отклонён.

fts.py РАБОЧАЯ_ПАПКА ПРОГРАММА_СВЕРКИ НАЧАЛЬНОЕ_ЧИСЛО ЗАПРОСОВ — серверы уже запущены (servers.sh up)."""
import random, sys
from compare import Port
from mcp_client import Mcp

PIECES = ['_', '__', ' ', '(', ')', '{', '}', ':', '^', ',', '\u2014', ' ', '(', ')', '_(', '_', '$', '\0']

def verdict(text):
    head, found, tail = text.partition('search_text: ')
    return tail[:-2] if found and len(head) < 17 else 'принят'

work, program, seed, total = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4])
random.seed(seed)
server, port = Mcp(18731), Port(program, work, ['mix', 'onec', 'mini'])
queries = {''.join(random.choice(PIECES) for _ in range(random.randint(1, 9))) for _ in range(total)}
bad = 0
for query in sorted(queries):
    args = dict(repo='mix', query=query)
    was = verdict(server.call('search_text', args)['result']['content'][0]['text'])
    now = verdict(port.call('search_text', args)['ok']['text'])
    if was != now:
        bad += 1
        print(repr(query), 'было', was, 'порт', now)
print('запросов', len(queries), 'расхождений', bad)
