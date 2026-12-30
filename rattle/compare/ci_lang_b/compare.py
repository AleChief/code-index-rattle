#!/usr/bin/env python3
"""Сверка ci_lang_b с оригиналом: compare.py [-v ВИД N] ФАЙЛ|ПАПКА|СПИСОК.txt ...

По каждому виду записей (functions, classes, imports, calls, variables):
  ключ  — доля записей, совпавших по ключевым полям (KEYS);
  всё   — доля записей, совпавших по всем полям;
  файлы — доля файлов, где список совпал целиком, вместе с порядком.
Доля — совпавшие / большее из двух чисел: её снижают и пропуск, и лишняя запись.
Файлы, которые tree-sitter разобрал с ошибками, считаются отдельно.
-v ВИД N — показать расхождения в первых N файлах.
Программы: ORACLE (rattle/oracle), PORT и TREES (cargo build --release здесь же) — пути в переменных окружения."""
import json, os, subprocess, sys
from collections import Counter
HERE = os.path.dirname(os.path.abspath(__file__))
ORACLE = os.environ.get('ORACLE', os.path.join(HERE, '../../oracle/target/debug/oracle'))
PORT = os.environ.get('PORT', os.path.join(HERE, 'target/release/port'))
TREES = os.environ.get('TREES', os.path.join(HERE, 'target/release/trees'))
EXTENSIONS = {'rs', 'js', 'jsx', 'ts', 'tsx', 'html', 'htm'}
KEYS = {'functions': ('name', 'qualified_name', 'line_start', 'line_end'), 'classes': ('name', 'bases', 'line_start', 'line_end'),
        'imports': ('module', 'name', 'alias', 'line', 'kind'), 'calls': ('caller', 'callee', 'line'), 'variables': ('name', 'line')}

def run(program, files):
    p = subprocess.run([program] + files, capture_output=True)
    if p.returncode: print('ОТКАЗ', program, p.returncode, p.stderr.decode(errors='replace')[-300:], files[:2])
    return [x for x in p.stdout.decode(errors='replace').split('\n') if x]

def records(program, files):
    return {r['path']: r for r in map(json.loads, run(program, files))}

def collect(args):
    files = []
    for a in args:
        if os.path.isdir(a):
            files += sorted(os.path.join(r, f) for r, _, fs in os.walk(a) for f in fs if f.rsplit('.', 1)[-1].lower() in EXTENSIONS)
        elif a.endswith('.txt'): files += [x.rstrip('\n') for x in open(a) if x.strip()]
        else: files.append(a)
    return files

def main():
    args = sys.argv[1:]; kind, limit = None, 0
    if '-v' in args:
        i = args.index('-v'); kind, limit = args[i + 1], int(args[i + 2]); del args[i:i + 3]
    files = collect(args)
    total = {g: {'files': 0, 'same': 0, **{k: [0] * 6 for k in KEYS}} for g in ('ok', 'ERR')}
    for start in range(0, len(files), 200):
        chunk = files[start:start + 200]
        state = {x.split('\t')[2]: x.split('\t')[0] for x in run(TREES, chunk)}
        ours = records(PORT, chunk)
        for path, a in records(ORACLE, chunk).items():
            if 'error' in a: print('оригинал отказался', path); continue
            b = ours.get(path)
            if b is None: print('НЕТ РАЗБОРА', path); continue
            t = total[state.get(path, 'ERR')]; t['files'] += 1; whole = a['lines_total'] == b['lines_total']
            for k, fields in KEYS.items():
                la, lb = a[k], b[k]; same = la == lb; whole = whole and same; s = t[k]
                full = [json.dumps(x, sort_keys=True, ensure_ascii=False) for x in la], [json.dumps(x, sort_keys=True, ensure_ascii=False) for x in lb]
                key = [Counter(tuple(x[f] for f in fields) for x in l) for l in (la, lb)]
                extra = Counter(full[0]) & Counter(full[1])
                for j, x in enumerate((len(la), len(lb), max(len(la), len(lb)), sum((key[0] & key[1]).values()), sum(extra.values()), same)): s[j] += x
                if not same and k == kind and limit > 0:
                    limit -= 1; print('--', path, state.get(path))
                    for sign, l, other in (('-', full[0], full[1]), ('+', full[1], full[0])):
                        for x in sorted((Counter(l) - Counter(other)).elements())[:5]: print('  ', sign, x[:300])
            t['same'] += whole
    share = lambda x, y: 100 * x / y if y else 100.0
    for g, t in total.items():
        if not t['files']: continue
        print(f"== {'без ошибок разбора' if g == 'ok' else 'с ошибками tree-sitter'}: файлов {t['files']}, совпали целиком {t['same']} ({share(t['same'], t['files']):.2f}%)")
        print('   вид         эталон    порт    ключ %     всё %   файлы %')
        for k in KEYS:
            s = t[k]; print(f'   {k:9} {s[0]:8} {s[1]:7} {share(s[3], s[2]):9.3f} {share(s[4], s[2]):9.3f} {share(s[5], t["files"]):9.2f}')

main()
