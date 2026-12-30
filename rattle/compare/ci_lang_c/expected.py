#!/usr/bin/env python3
"""expected.py ФАЙЛ...: записать рядом ФАЙЛ.txt — ожидаемый разбор, как его даёт оригинал (rattle/oracle).
Так сделаны ожидания в crates/ci_lang_c/tests/cases. Вид строк повторяет tests/common/mod.rs.
С --port печатает разницу между оригиналом и портом, ничего не записывая.
Файл ИМЯ.РАСШИРЕНИЕ.snippets — много коротких отрывков через строку «---»; ожидание каждого стоит после строки «=>»
и переписывается на месте."""
import sys, json, subprocess, os, difflib, tempfile
HERE = os.path.dirname(os.path.abspath(__file__))
ORACLE = os.environ.get('ORACLE', os.path.join(HERE, '../../oracle/target/debug/oracle'))
PORT = os.environ.get('PORT', os.path.join(HERE, 'target/debug/port'))

def one(value):
    return '-' if value is None else value.replace('\\', '\\\\').replace('\n', '\\n').replace('\r', '\\r').replace('\t', '\\t')

def render(r):
    out = []
    for f in r['functions']:
        out.append(f"F {one(f['name'])} | {one(f['qualified_name'])} | {f['line_start']}-{f['line_end']} | {one(f['args'])} | {one(f['return_type'])} | {one(f['docstring'])} | "
                   f"{'async' if f['is_async'] else '-'} | {one(f['override_type'])} | {one(f['override_target'])} | {f['node_hash'][:12]}")
    for c in r['classes']:
        out.append(f"C {one(c['name'])} | {c['line_start']}-{c['line_end']} | {one(c['bases'])} | {one(c['docstring'])} | {c['node_hash'][:12]}")
    for i in r['imports']: out.append(f"I {one(i['module'])} | {one(i['name'])} | {one(i['alias'])} | {i['kind']} | {i['line']}")
    for v in r['variables']: out.append(f"V {one(v['name'])} | {one(v['value'])} | {v['line']}")
    for c in r['calls']: out.append(f"L {one(c['caller'])} > {one(c['callee'])} : {c['line']}")
    if r['incomplete']: out.append(f"X {r['incomplete']['line'] or 0} | {', '.join(r['incomplete']['missing'])}")
    out.append(f"N {r['lines_total']}")
    return '\n'.join(out) + '\n'

def run(program, path):
    return render(json.loads(subprocess.run([program, path], capture_output=True, check=True).stdout))

def snippets(program, path):
    extension = path.split('.')[-2]
    sources = [part.split('\n=>\n')[0].strip('\n') + '\n' for part in open(path, newline='').read().split('\n---\n')]
    with tempfile.TemporaryDirectory() as folder:
        names = [os.path.join(folder, f'{i}.{extension}') for i in range(len(sources))]
        for name, source in zip(names, sources):
            open(name, 'w', newline='').write(source)
        lines = subprocess.run([program] + names, capture_output=True, check=True).stdout.decode().splitlines()
        found = {r['path']: render(r) for r in map(json.loads, filter(None, lines))}
        return '---\n'.join(source + '=>\n' + found[name] for name, source in zip(names, sources))

if __name__ == '__main__':
    check = '--port' in sys.argv
    for path in [a for a in sys.argv[1:] if a != '--port']:
        if path.endswith('.snippets'):
            text = snippets(ORACLE, path)
            if check:
                d = list(difflib.unified_diff(text.splitlines(), snippets(PORT, path).splitlines(), 'оригинал', 'порт', lineterm='', n=3))
                print(path, 'совпал' if not d else '\n' + '\n'.join(d))
            else:
                open(path, 'w', newline='').write(text)
            continue
        text = run(ORACLE, path)
        if check:
            d = list(difflib.unified_diff(text.splitlines(), run(PORT, path).splitlines(), 'оригинал', 'порт', lineterm='', n=0))
            print(path, 'совпал' if not d else '\n' + '\n'.join(d))
        else:
            open(path + '.txt', 'w', newline='').write(text)
