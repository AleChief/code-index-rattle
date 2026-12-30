"""Снимает эталон для crates/ci_tools/tests/original.rs: индексы и ответы живого оригинала.

fixture.py РАБОЧАЯ_ПАПКА ПАПКА_ФИКСТУР ЧИСЛО_НА_ИНСТРУМЕНТ

Набор — малый (corpus.py без папки оригинала). Берутся вызовы без ключей, о которых судит сервер, и с
точными алиасами; из них — по одному на каждую форму ответа, в порядке хеша аргументов."""
import collections, hashlib, json, sys
from pathlib import Path
from cases import C
from compare import strip
from mcp_client import Mcp

SEARCH = {'query', 'limit', 'offset', 'language', 'path_glob'}
SYMBOL = {'name', 'offset', 'language', 'path_glob', 'path'}
CALLS = {'offset', 'function_name', 'name', 'symbol', 'language', 'limit', 'path_glob', 'callee_path_glob', 'include_event_xml'}
GREP = {'offset', 'pattern', 'regex', 'query', 'language', 'limit', 'path_glob', 'glob', 'context_lines'}
FILE = {'path'}
SETS = {'repos', 'max_response_bytes'}
KEYS = {
    'search_function': SEARCH, 'search_class': SEARCH, 'search_text': SEARCH,
    'get_function': SYMBOL, 'get_class': SYMBOL, 'find_symbol': SYMBOL | SETS | {'symbol', 'query', 'limit'},
    'get_callers': CALLS, 'get_callees': CALLS - {'callee_path_glob', 'include_event_xml'},
    'find_path': {'from', 'to', 'max_depth', 'language'},
    'get_call_tree': {'root', 'direction', 'max_depth', 'depth', 'max_nodes', 'language', 'max_response_bytes', 'offset'},
    'get_imports': {'file_id', 'module', 'path', 'file_path', 'language', 'limit', 'offset'},
    'get_file_summary': FILE | {'list', 'offset'}, 'stat_file': FILE,
    'read_file': FILE | {'line_start', 'line_end', 'start_line', 'end_line'},
    'grep_body': GREP, 'grep_code': GREP | SETS, 'grep_text': GREP | SETS,
    'list_files': {'pattern', 'glob', 'path_glob', 'path_prefix', 'path', 'language', 'limit', 'offset'} | SETS,
}
ALIASES = ('mix', 'onec', 'mini')

def is_plain(tool, args):
    """Вызов, который сервер передаёт инструменту как есть."""
    if tool not in KEYS or not set(args) <= KEYS[tool] | {'repo'}:
        return False
    # Привязок 1С в `ci_tools` нет: их сверяют `ci_mcp/tools.py` и `ci_bsl_tools`.
    if tool in ('get_callers', 'get_call_tree') and args.get('repo') == 'onec':
        return False
    if 'repos' in args:
        repos = args['repos']
        return 'repo' not in args and isinstance(repos, list) and len(repos) > 0 and all(r in ALIASES for r in repos)
    return args.get('repo') in ALIASES and 'max_response_bytes' not in set(args) - ({'max_response_bytes'} if tool == 'get_call_tree' else set())

def shape(value, depth=3):
    """Форма ответа: имена полей и пустота списков."""
    if isinstance(value, dict):
        if depth == 0:
            return 'object'
        return tuple((k if '/' not in k and '.' not in k else 'путь', shape(v, depth - 1)) for k, v in sorted(value.items()))
    if isinstance(value, list):
        return 'пусто' if not value else ('список', shape(value[0], depth - 1) if depth else '')
    return type(value).__name__

def main():
    work, target, count = Path(sys.argv[1]), Path(sys.argv[2]), int(sys.argv[3])
    server, taken, out = Mcp(18731), collections.Counter(), []
    seen, texts = set(), set()
    order = lambda case: hashlib.sha256(json.dumps(case, ensure_ascii=False, sort_keys=True).encode()).digest()
    for tool, args in sorted(C, key=order):
        case = json.dumps([tool, args], ensure_ascii=False, sort_keys=True)
        if case in texts or taken[tool] >= count or not is_plain(tool, args):
            continue
        texts.add(case)
        reply = server.call(tool, args)
        if 'error' in reply:
            answer = dict(refusal=reply['error']['message'])
        else:
            text = reply['result']['content'][0]['text']
            if reply['result'].get('isError'):
                answer = dict(refusal=text)
            else:
                try:
                    answer = dict(answer=strip(json.loads(text)))
                except ValueError:
                    answer = dict(raw=text)
        text = json.dumps(answer, ensure_ascii=False)
        # Подсказку о привязке даёт язык 1С, а `onec` в наборе записан без него.
        if len(text) > 4000 or 'есть привязка вне кода' in text:
            continue
        form = (tool, tuple(sorted(args)), shape(answer))
        if form in seen:
            continue
        seen.add(form)
        taken[tool] += 1
        out.append(json.dumps(dict(tool=tool, args=args, **answer), ensure_ascii=False))
    target.mkdir(exist_ok=True)
    (target / 'answers.jsonl').write_text('\n'.join(sorted(out)) + '\n', encoding='utf-8')
    for alias in ALIASES:
        index = json.loads((work / f'out/{alias}.index.json').read_text())
        index['root'] = ''
        text = json.dumps(index, ensure_ascii=False, separators=(',', ':'))
        (target / f'{alias}.index.json').write_text(text + '\n', encoding='utf-8')
    print(sum(taken.values()), dict(taken))

main()
