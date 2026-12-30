"""Сверка порта с живым оригиналом: ответы tools/call на одни и те же аргументы.

compare.py РАБОЧАЯ_ПАПКА ПРОГРАММА_СВЕРКИ [инструмент...]

Не сравниваются номера строк базы (id, file_id), время индексации и размеры сжатого текста."""
import collections, json, subprocess, sys
from cases import C, ONE
from mcp_client import Mcp

DROP = {'id', 'file_id', 'indexed_at', 'compressed_bytes'}

class Port:
    """Порт под слоем ci_mcp поверх выгруженных индексов: строка запроса — строка ответа."""
    def __init__(self, program, work, repos):
        command = [program] + [f'{work}/out/{alias}.index.json' for alias in repos]
        self.process = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding='utf-8')

    def call(self, tool, args):
        self.process.stdin.write(json.dumps(dict(tool=tool, args=args), ensure_ascii=False) + '\n')
        self.process.stdin.flush()
        line = self.process.stdout.readline()
        if not line:
            sys.exit(f'порт упал на {tool} {json.dumps(args, ensure_ascii=False)[:400]}')
        return json.loads(line)

def strip(value):
    if isinstance(value, dict):
        return {k: strip(v) for k, v in value.items() if k not in DROP}
    return [strip(v) for v in value] if isinstance(value, list) else value

def key_order(value):
    items = value.items() if isinstance(value, dict) else enumerate(value) if isinstance(value, list) else ()
    for key, inner in items:
        if isinstance(value, dict):
            yield key
        yield from key_order(inner)

def parse(text):
    try:
        value = json.loads(text)
    except ValueError:
        return dict(raw=text)
    return dict(text=strip(value), keys=list(key_order(value)))

def of_original(server, tool, args):
    reply = server.call(tool, args)
    if 'error' in reply:
        return dict(error=reply['error']['message'], data=reply['error'].get('data'))
    reply = reply['result']
    return dict(parse(reply['content'][0]['text']), structured=strip(reply.get('structuredContent')),
                is_error=reply.get('isError', False), blocks=len(reply['content']))

def of_port(port, tool, args):
    reply = port.call(tool, args)
    if 'error' in reply:
        return dict(error=reply['error']['message'], data=reply['error']['data'])
    reply = reply['ok']
    return dict(parse(reply['text']), structured=strip(reply['structured']), is_error=reply['isError'], blocks=1)

def differences(a, b, path=''):
    if type(a) is not type(b):
        return [(path, a, b)]
    out = []
    if isinstance(a, dict):
        for key in sorted(set(a) | set(b)):
            if key in a and key in b:
                out += differences(a[key], b[key], f'{path}.{key}')
            else:
                out.append((f'{path}.{key}', a.get(key, '<нет>'), b.get(key, '<нет>')))
    elif isinstance(a, list):
        if len(a) != len(b):
            out.append((path + '#длина', len(a), len(b)))
        for number, (x, y) in enumerate(zip(a, b)):
            out += differences(x, y, f'{path}[{number}]')
    elif a != b:
        out.append((path, a, b))
    return out

def main():
    work, program, only = sys.argv[1], sys.argv[2], set(sys.argv[3:])
    total, wrong = collections.Counter(), collections.Counter()
    for title, cases, port_number, repos in (('все репозитории', C, 18731, ('mini', 'mix', 'onec')),
                                             ('один репозиторий', ONE, 18732, ('mini',))):
        server, port = Mcp(port_number), Port(program, work, repos)
        for tool, args in cases:
            if only and tool not in only:
                continue
            total[tool] += 1
            found = differences(of_original(server, tool, args), of_port(port, tool, args))
            if found:
                wrong[tool] += 1
                print(title, tool, json.dumps(args, ensure_ascii=False)[:300])
                for where, was, now in found[:4]:
                    print('   ', where, '\n      оригинал', json.dumps(was, ensure_ascii=False)[:400],
                          '\n      порт    ', json.dumps(now, ensure_ascii=False)[:400])
    print(f'{"инструмент":18} сравнений расхождений')
    for tool in sorted(total):
        print(f'{tool:18} {total[tool]:9} {wrong[tool]:12}')
    print(f'{"итого":18} {sum(total.values()):9} {sum(wrong.values()):12}')

if __name__ == '__main__':
    main()
