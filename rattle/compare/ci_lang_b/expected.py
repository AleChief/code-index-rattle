#!/usr/bin/env python3
"""expected.py [--port] РАСШИРЕНИЕ ФАЙЛ: разбор кусков кода из ФАЙЛА, разделённых строкой `----`.
Без --port пишет рядом ФАЙЛ.expected — разбор оригинала (rattle/oracle); так сделаны ожидания в
crates/ci_lang_b/tests/cases. Куски, которые tree-sitter разбирает с ошибкой, в ожидания не идут: программа
их назовёт и ничего не запишет. С --port печатает разницу между оригиналом и портом.
Вид строк повторяет crates/ci_lang_b/tests/common/mod.rs."""
import difflib, json, os, subprocess, sys, tempfile
HERE = os.path.dirname(os.path.abspath(__file__))
ORACLE = os.environ.get('ORACLE', os.path.join(HERE, '../../oracle/target/debug/oracle'))
PORT = os.environ.get('PORT', os.path.join(HERE, 'target/release/port'))
TREES = os.environ.get('TREES', os.path.join(HERE, 'target/release/trees'))

def one(value):
    return '-' if value is None else value.replace('\\', '\\\\').replace('\n', '\\n').replace('\r', '\\r').replace('\t', '\\t')

def render(r):
    out = []
    for f in r['functions']:
        out.append(f"F {one(f['name'])} | {one(f['qualified_name'])} | {f['line_start']}-{f['line_end']} | {one(f['args'])} | {one(f['return_type'])} | {one(f['docstring'])} | "
                   f"{'async' if f['is_async'] else '-'} | {f['node_hash'][:12]}")
    for c in r['classes']:
        out.append(f"C {one(c['name'])} | {c['line_start']}-{c['line_end']} | {one(c['bases'])} | {one(c['docstring'])} | {c['node_hash'][:12]}")
    for i in r['imports']: out.append(f"I {one(i['module'])} | {one(i['name'])} | {one(i['alias'])} | {i['kind']} | {i['line']}")
    for v in r['variables']: out.append(f"V {one(v['name'])} | {one(v['value'])} | {v['line']}")
    for c in r['calls']: out.append(f"L {one(c['caller'])} > {one(c['callee'])} : {c['line']}")
    out.append(f"N {r['lines_total']}")
    return '\n'.join(out) + '\n'

def run(program, paths):
    return subprocess.run([program] + paths, capture_output=True, check=True).stdout.decode().split('\n')

def main():
    check = '--port' in sys.argv
    extension, name = [a for a in sys.argv[1:] if a != '--port']
    pieces = open(name, encoding='utf-8', newline='').read().split('\n----\n')
    with tempfile.TemporaryDirectory() as folder:
        paths = []
        for i, piece in enumerate(pieces):
            paths.append(os.path.join(folder, f'{i:04}.{extension}'))
            open(paths[-1], 'w', encoding='utf-8', newline='').write(piece)
        broken = [x.split('\t')[2] for x in run(TREES, paths) if x.startswith('ERR')]
        answers = [{r['path']: r for r in map(json.loads, filter(None, run(p, paths)))} for p in ([ORACLE, PORT] if check else [ORACLE])]
        if check:
            same = 0
            for path, piece in zip(paths, pieces):
                a, b = (render(x[path]) for x in answers)
                if a == b: same += 1; continue
                print('==', '(ошибка разбора tree-sitter)' if path in broken else '', '\n' + piece)
                print('\n'.join(list(difflib.unified_diff(a.splitlines(), b.splitlines(), lineterm='', n=0))[2:]))
            print(f'совпало {same} из {len(pieces)}, из них с ошибкой разбора tree-sitter {len(broken)}')
        elif broken:
            print('с ошибкой разбора:', *('\n' + pieces[paths.index(p)] for p in broken)); sys.exit(1)
        else:
            open(name + '.expected', 'w', encoding='utf-8', newline='').write('----\n'.join(render(answers[0][p]) for p in paths))

main()
