#!/usr/bin/env python3
"""Имена функций и классов, которые нашёл оригинал и не нашёл порт: lost_names.py ОРИГИНАЛ ПОРТ РАСШИРЕНИЕ[,…] ПАПКА...

ОРИГИНАЛ — программа из rattle/oracle, ПОРТ — `target/release/port` из compare/ci_lang_a, ci_lang_b или ci_lang_c (`cargo build --release`).
Сверка compare.py сравнивает все поля и судит только о файлах без ошибок разбора. Здесь вопрос проще: что потеряно, в любых файлах.
Часть строк — ложные имена самого оригинала (`if`, тип вместо имени): последний столбец показывает исходную строку.
-n N — напечатать не больше N строк (по умолчанию 200). Код 0 всегда: решает человек."""
import argparse, collections, json, os, subprocess
from concurrent.futures import ThreadPoolExecutor


def records(program, path):
    done = subprocess.run([program, path], capture_output=True)
    try:
        return json.loads(done.stdout)
    except ValueError:
        return None


def compare(options, path):
    theirs, ours = records(options.original, path), records(options.port, path)
    if theirs is None or ours is None:
        return [(path, 'нет ответа', 'оригинал' if theirs is None else 'порт', 0, '')]
    lines = open(path, encoding='utf-8', errors='replace').read().split('\n')
    found = []
    for kind in ('functions', 'classes'):
        missing = collections.Counter(x['name'] for x in theirs[kind]) - collections.Counter(x['name'] for x in ours[kind])
        for name in missing:
            known = {x['line_start'] for x in ours[kind] if x['name'] == name}
            at = next((x['line_start'] for x in theirs[kind] if x['name'] == name and x['line_start'] not in known), 1)
            found.append((path, kind, name, at, lines[at - 1].strip()[:110]))
    return found


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('original')
    parser.add_argument('port')
    parser.add_argument('extensions')
    parser.add_argument('folders', nargs='+')
    parser.add_argument('-n', type=int, default=200)
    options = parser.parse_args()
    ends = tuple('.' + x for x in options.extensions.split(','))
    files = [os.path.join(d, f) for root in options.folders for d, _, names in os.walk(root) for f in sorted(names) if f.endswith(ends)]
    with ThreadPoolExecutor(os.cpu_count()) as pool:
        found = [x for part in pool.map(lambda path: compare(options, path), files) for x in part]
    print(f'файлов {len(files)}, потеряно имён {len(found)}')
    for path, kind, name, line, text in found[:options.n]:
        print(f'{path}:{line} | {kind} | {name} | {text}')


main()
