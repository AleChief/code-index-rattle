#!/usr/bin/env python3
"""Сверка ci_lang_c с оригиналом: compare.py [-n N] [-k ВИД] [--by-file] [--fields] [--clean|--broken] ФАЙЛ|ПАПКА|СПИСОК.txt ...

Ключевые поля: functions, classes — name и line_start; imports — module, line, kind;
calls — caller, callee, line; variables — name и line. «Полно» — совпали все поля.
Доля — совпавшие записи / большее из двух чисел записей, по каждому файлу отдельно.
Файлы делятся на те, что tree-sitter оригинала разобрал без ошибок, и остальные (узлы ERROR или MISSING).

-n N — примеры расхождений; -k ВИД — только этого вида (ещё incomplete); --fields — чем отличаются записи с общим ключом;
--by-file — где расхождений больше всего; --clean, --broken — только одна из двух групп.
Программы: ORACLE (rattle/oracle), PORT и TREES (cargo build здесь же) — пути в переменных окружения."""
import sys, json, subprocess, collections, os, random
from concurrent.futures import ThreadPoolExecutor
HERE = os.path.dirname(os.path.abspath(__file__))
ORACLE = os.environ.get('ORACLE', os.path.join(HERE, '../../oracle/target/debug/oracle'))
PORT = os.environ.get('PORT', os.path.join(HERE, 'target/debug/port'))
TREES = os.environ.get('TREES', os.path.join(HERE, 'target/debug/trees'))
EXTENSIONS = {'bsl', 'os', 'c', 'h', 'cpp', 'cxx', 'cc', 'hpp', 'hxx', 'hh', 'cs', 'php', 'php5', 'phtml', 'rb', 'swift'}
KEYS = {'functions': ('name', 'line_start'), 'classes': ('name', 'line_start'), 'imports': ('module', 'line', 'kind'),
        'calls': ('caller', 'callee', 'line'), 'variables': ('name', 'line')}
args = sys.argv[1:]; n = 0; only = None; by_file = False; fields = False; group = None; files = []
i = 0
while i < len(args):
    a = args[i]
    if a == '-n': i += 1; n = int(args[i])
    elif a == '-k': i += 1; only = args[i]
    elif a == '--by-file': by_file = True
    elif a == '--fields': fields = True
    elif a in ('--clean', '--broken'): group = a[2:]
    elif os.path.isdir(a):
        files += sorted(os.path.join(r, f) for r, _, fs in os.walk(a) for f in fs if f.rsplit('.', 1)[-1].lower() in EXTENSIONS)
    elif a.endswith('.txt'): files += [x.rstrip('\n') for x in open(a) if x.strip()]
    else: files.append(a)
    i += 1

def records(program, chunk):
    p = subprocess.run([program] + chunk, capture_output=True)
    if p.returncode: print('ОТКАЗ', program, p.returncode, p.stderr.decode()[-500:], chunk[:3])
    return {r['path']: r for r in map(json.loads, filter(None, p.stdout.decode().split('\n')))}

def run(chunk):
    broken = set(subprocess.run([TREES, '-q'] + chunk, capture_output=True).stdout.decode().split('\n'))
    if group: chunk = [f for f in chunk if (f in broken) == (group == 'broken')]
    if not chunk: return {}, {}, broken
    return records(ORACLE, chunk), records(PORT, chunk), broken

class Totals:
    def __init__(self):
        self.files = self.exact = self.lines = self.order = self.ordered = 0
        self.incomplete = [0, 0, 0]; self.fields = collections.Counter()
        self.kinds = {k: [0, 0, 0, 0, 0] for k in KEYS}
totals = {'clean': Totals(), 'broken': Totals()}; examples = collections.defaultdict(list); worst = collections.Counter(); errors = []
chunks = [files[i:i+60] for i in range(0, len(files), 60)]
with ThreadPoolExecutor(2) as pool:
    for oracle, port, broken in pool.map(run, chunks):
        for p, ra in oracle.items():
            if 'error' in ra: errors.append(p); continue
            rb = port.get(p)
            if rb is None: print('НЕТ РАЗБОРА', p); continue
            t = totals['broken' if p in broken else 'clean']
            t.files += 1; t.lines += ra['lines_total'] != rb['lines_total']
            same = ra['incomplete'] == rb['incomplete']
            for j, x in enumerate((ra['incomplete'] is not None, rb['incomplete'] is not None, same)): t.incomplete[j] += x
            if not same and n and only == 'incomplete': print('INC', p, ra['incomplete'], rb['incomplete'])
            for k, key in KEYS.items():
                la, lb = ra[k], rb[k]
                count = lambda rows, f: collections.Counter(map(f, rows))
                short = lambda x: tuple(x[f] for f in key)
                full = lambda x: json.dumps(x, sort_keys=True)
                ka, kb, fa, fb = count(la, short), count(lb, short), count(la, full), count(lb, full)
                m = sum((ka & kb).values()); s = t.kinds[k]
                for j, x in enumerate((len(la), len(lb), m, sum((fa & fb).values()), max(len(la), len(lb)))): s[j] += x
                same = same and la == lb
                if m != len(la) or m != len(lb): worst[(k, p)] += len(la) + len(lb) - 2 * m
                if n and only in (None, k):
                    examples[k] += [('-', p) + x for x in ka - kb] + [('+', p) + x for x in kb - ka]
                if k == 'calls':
                    if fa == fb: t.ordered += 1; t.order += la == lb
                    continue
                by_key = {short(x): x for x in la}
                for x in lb:
                    y = by_key.get(short(x))
                    for f in x if y else ():
                        if x[f] != y[f]:
                            t.fields[k + '.' + f] += 1
                            if fields and only in (None, k) and f not in ('body', 'node_hash') and t.fields[k + '.' + f] <= n:
                                print('ПОЛЕ', k, f, p, *short(x), '\n   оригинал:', repr(y[f])[:300], '\n   порт:    ', repr(x[f])[:300])
            t.exact += same
share = lambda a, b: f'{100 * a / b:.3f}%' if b else '-'
for name, t in totals.items():
    if not t.files: continue
    print(f"== {'разобраны без ошибок' if name == 'clean' else 'с ошибками tree-sitter'}: файлов {t.files}, совпали полностью {t.exact} ({share(t.exact, t.files)}), строк не сошлось {t.lines}")
    for k, s in t.kinds.items():
        print(f'{k:10} оригинал {s[0]:7} порт {s[1]:7} общих {s[2]:7} ключ {share(s[2], s[4]):>9} полно {share(s[3], s[4]):>9}')
    print(f'порядок вызовов: {t.order} из {t.ordered}; incomplete: оригинал {t.incomplete[0]}, порт {t.incomplete[1]}, одинаково {t.incomplete[2]}; поля: {dict(t.fields)}')
if errors: print('оригинал отказался:', len(errors), errors[:5])
if by_file:
    for (k, p), c in worst.most_common(40): print(c, k, p)
random.seed(1)
for k, rows in examples.items():
    random.shuffle(rows)
    for sign, p, *key in rows[:n]:
        line = key[KEYS[k].index('line' if 'line' in KEYS[k] else 'line_start')]
        print(sign, k, f'{p}:{line}', *[x for x in key if x != line], '|', open(p, errors='replace').read().split('\n')[line - 1].strip()[:110])
