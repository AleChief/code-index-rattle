"""Индексирует РАБОЧАЯ_ПАПКА/repos оригиналом и выгружает индексы для порта.

index.py РАБОЧАЯ_ПАПКА ПРОГРАММА_ОРИГИНАЛА ПРЕДЕЛ_ФАЙЛА_С_КОДОМ РЕПО=ЯЗЫК...

Файлы добавляются по одному в порядке путей: номера строк базы идут так же, как в порте,
и порядок выдачи сравним. Пишет home/daemon.toml, home/one.toml и out/РЕПО.index.json."""
import json, os, shutil, sqlite3, subprocess, sys
from pathlib import Path

def rows(base, query, args=()):
    cur = base.execute(query, args)
    names = [d[0] for d in cur.description]
    return [dict(zip(names, row)) for row in cur]

def marks(base, file):
    found = base.execute('select lossy, derived_line from file_marks where file_id=?', (file,)).fetchone()
    return dict(is_lossy=bool(found and found[0]), derived_line=found and found[1] or 0)

def dump(root, alias):
    base = sqlite3.connect(f'file:{root}/.code-index/index.db?mode=ro', uri=True)
    files = []
    for f in rows(base, 'select * from files order by id'):
        i = f['id']
        text = base.execute('select count(*) from text_contents where file_id=?', (i,)).fetchone()[0]
        code = base.execute('select oversize from file_contents where file_id=?', (i,)).fetchone()
        oversize = bool(code and code[0])
        content = '' if oversize and not text else (root / f['path']).read_bytes().decode('utf-8', 'replace')
        def table(name):
            return rows(base, f'select * from {name} where file_id=? order by id', (i,))
        files.append(dict(path=f['path'], language=f['language'], category='code' if code else 'text',
            also_text=bool(code and text), content_hash=f['content_hash'], size=f['file_size'] or 0,
            mtime=f['mtime'] or 0, indexed_at=f['indexed_at'], lines_total=f['lines_total'],
            oversize=oversize, content=content,
            **marks(base, i),
            issues=rows(base, 'select * from file_parse_issues where file_id=?', (i,)),
            **{name: table(name) for name in ('functions', 'classes', 'imports', 'calls', 'variables')}))
    return dict(alias=alias, root=str(root), files=files)

def config(limit, repos, work):
    out = ['[daemon]', 'http_host = "127.0.0.1"', 'http_port = 0', '',
           '[mcp]', 'dedup_enabled = false', '', '[indexer]', f'max_code_file_size_bytes = {limit}']
    for alias, language in repos:
        out += ['', '[[paths]]', f'path = "{work}/orig/{alias}"', f'alias = "{alias}"', f'language = "{language}"']
    return '\n'.join(out) + '\n'

def main():
    work, program, limit = Path(sys.argv[1]).resolve(), sys.argv[2], int(sys.argv[3])
    repos = [item.split('=') for item in sys.argv[4:]]
    for name in ('home', 'out', 'logs'):
        (work / name).mkdir(exist_ok=True)
    (work / 'home/daemon.toml').write_text(config(limit, repos, work))
    (work / 'home/one.toml').write_text(config(limit, repos[-1:], work))
    env = dict(os.environ, CODE_INDEX_HOME=str(work / 'home'), HOME=str(work / 'home'))
    for alias, _ in repos:
        source, root = work / 'repos' / alias, work / 'orig' / alias
        shutil.rmtree(root, ignore_errors=True)
        (root / '.code-index').mkdir(parents=True)
        (root / '.code-index/config.json').write_text(json.dumps({'max_code_file_size_bytes': limit}))
        paths = sorted((p.relative_to(source).as_posix() for p in source.rglob('*') if p.is_file()),
                       key=lambda path: path.encode())
        for path in paths:
            target = root / path
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(source / path, target)
            done = subprocess.run([program, 'index', '--path', str(root)], env=env, capture_output=True, text=True)
            if done.returncode:
                sys.exit(f'{path}: {done.stderr[-800:]}')
        found = dump(root, alias)
        (work / f'out/{alias}.index.json').write_text(json.dumps(found, ensure_ascii=False))
        print(alias, 'файлов', len(paths), 'в индексе', len(found['files']))

main()
