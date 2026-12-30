#!/usr/bin/env python3
"""ci_guard против настоящего code-index-guard: stdout и код выхода побайтно, журнал по полям.

compare.py answers [convert|nolist|build|server] [КОМАНД] [ИСПОРЧЕННЫХ] [ЗЕРНО...]  случайные и перебранные вводы
compare.py journal            строка порта против строки таблицы hook_events
compare.py repo ПАПКА         Read, cat, grep и Grep по каждому файлу; папка копируется
compare.py probes ОРИГИНАЛ    набор проб оригинала (ОРИГИНАЛ — папка его исходников) на обеих программах
compare.py known              известные расхождения из DIFFERENCES.md

Пути берутся из окружения: ORIG и PORT — программы code-index-guard, INDEXER — code-index оригинала,
CONVERTER — guard-index из этой папки, SERVER — ci_mcp (нужен только для server, тогда CONVERTER не нужен), WORK — рабочая папка. Код в папках не запускается.
"""
import collections, fcntl, json, os, re, shutil, sqlite3, subprocess, sys, time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.dont_write_bytecode = True
from folders import F, ORIG, PORT, WORK, index, make, put
from inputs import ARGS, ENV, inputs


def run(program, args, data, env=ENV):
    r = subprocess.run([program, *args], input=data, env=env, capture_output=True)
    return r.returncode, r.stdout, r.stderr


def make_folders(mode):
    """Каталоги и блокировки каталога live: пока файлы открыты, его «обслуживает» эта программа."""
    make(mode)
    held = [open(F / 'live/.code-index' / n, 'w') for n in ('index.lock.lck', 'index.rattle.lock.lck')]
    for f in held:
        fcntl.flock(f, fcntl.LOCK_EX)
    return held


def answers(mode='convert', commands='6000', spoiled='3000', *seeds):
    held = make_folders(mode)
    failed = 0
    for seed in seeds or ('11', '12', '13'):
        cases, rnd = inputs(int(commands), int(spoiled), int(seed))
        work = [(kind, data, rnd.choice(ARGS)) for kind, data in cases]
        work += [('--list-roots', b'', a) for a in (['--list-roots'], ['--list-roots', '--mcp-prefix', 'mcp__ci__'], ['--mcp-prefix', '--list-roots'])]
        table = collections.defaultdict(lambda: [0, 0, 0])
        with ThreadPoolExecutor(4) as pool:
            for (kind, data, args), o, p in pool.map(lambda c: (c, run(ORIG, c[2], c[1]), run(PORT, c[2], c[1])), work):
                differs = o[:2] != p[:2] or p[0] != 0
                for name in (kind, 'итого'):
                    row = table[name]
                    row[0] += 1; row[1] += b'"deny"' in o[1]; row[2] += differs
                if differs:
                    failed += 1
                    if failed <= 12:
                        print('---', kind, args, data[:600].decode('utf8', 'replace'), '\n  оригинал', o, '\n  порт    ', p)
        print(f'зерно {seed}: {"вид":14}{"всего":>8}{"отказов":>10}{"расхождений":>13}')
        table['итого'] = table.pop('итого')
        for name, row in table.items():
            print(f'{"":10}{name:14}{row[0]:8}{row[1]:10}{row[2]:13}')
    del held
    return failed


def journal():
    held = make_folders('convert')
    J = WORK / 'journal'; shutil.rmtree(J, ignore_errors=True)
    put(J / 'guard.toml', f'events_db = "{J}/events.db"\n' + (F / 'guard.toml').read_text())
    cases, rnd = inputs(700, 150, 7)
    rnd.shuffle(cases)

    def last_of_original():
        if not (J / 'events.db').exists():
            return 0, None
        c = sqlite3.connect(J / 'events.db'); c.row_factory = sqlite3.Row
        count = c.execute('SELECT count(*) FROM hook_events').fetchone()[0]
        row = c.execute('SELECT * FROM hook_events ORDER BY id DESC LIMIT 1').fetchone(); c.close()
        return count, dict(row) if row else None

    def last_of_port():
        if not (J / 'events.db.jsonl').exists():
            return 0, None
        lines = (J / 'events.db.jsonl').read_text().splitlines()
        return len(lines), json.loads(lines[-1])

    before = 0; silent = failed = 0
    for i, (kind, data) in enumerate(cases[:900]):
        env = dict(ENV, CODE_INDEX_GUARD_CONFIG=str(J / 'guard.toml'))
        if i % 3: env['CLAUDE_CODE_ENTRYPOINT'] = ['', 'cli'][i % 2]
        if i % 4 == 0 and kind != 'порча' and data[:1] == b'{':
            try: data = json.dumps(dict(json.loads(data), session_id='с1', hook_event_name='PreToolUse', agent_id=[None, 7, 'a'][i % 3])).encode()
            except ValueError: pass
        for program in (ORIG, PORT):
            run(program, ['--list-roots'] if i % 50 == 0 else [], data, env)
        (count, o), (count_of_port, p) = last_of_original(), last_of_port()
        if count != count_of_port:
            sys.exit(f'число строк: {count} и {count_of_port} после {data[:300]}')
        if count == before:
            silent += 1; continue
        before = count
        del o['id']
        if o['details'] is not None: o['details'] = json.loads(o['details'])
        same = list(o) == list(p) and all(o[k] == p[k] for k in o if k not in ('ts', 'duration_ms'))
        if not same or not re.fullmatch(r'\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z', p['ts']) or not isinstance(p['duration_ms'], int):
            failed += 1; print('---', data[:300], '\n ', o, '\n ', p)
    print(f'вызовов 900, обе программы не записали {silent}, расхождений {failed}')
    del held
    return failed


def repo(folder):
    R = WORK / 'repo'; shutil.rmtree(R, ignore_errors=True)
    shutil.copytree(folder, R / 'copy', symlinks=True, ignore=shutil.ignore_patterns('.git', '.code-index'))
    files = [p for p in sorted((R / 'copy').rglob('*')) if p.is_file()]
    index(R / 'copy', 'build')
    put(R / 'guard.toml', f'[[local]]\npath = "{R}/copy"\n')
    env = {'CODE_INDEX_GUARD_CONFIG': str(R / 'guard.toml'), 'HOME': '/x'}
    count = denied = failed = 0
    for p in files:
        rel = p.relative_to(R / 'copy')
        for tool, i in (('Read', {'file_path': str(p)}), ('Bash', {'command': f'cat {rel}'}), ('Bash', {'command': f'grep -n x {rel}'}), ('Grep', {'pattern': 'x', 'path': str(p)})):
            data = json.dumps({'tool_name': tool, 'tool_input': i, 'cwd': str(R / 'copy')}).encode()
            o, q = run(ORIG, [], data, env), run(PORT, [], data, env)
            count += 1; denied += b'"deny"' in o[1]
            if o[:2] != q[:2]:
                failed += 1; print('---', tool, rel, o, q)
    print(f'файлов {len(files)}, сравнений {count}, отказов {denied}, расхождений {failed}')
    shutil.rmtree(R)
    return failed


def probes(original):
    P = WORK / 'probes'; shutil.rmtree(P, ignore_errors=True)
    for n in ('one', 'two', 'three'):
        for name, text in {'Cargo.toml': '[package]\n', 'Cargo.lock': '#\n', '.gitignore': 'target\n', 'README.md': '#\n', 'src/main.rs': 'fn main() {}\n', 'target/release/x.d': 'x\n'}.items():
            put(P / n / name, text)
        index(P / n)
    put(P / 'plain/readme.txt')
    put(P / 'daemon.toml', ''.join(f'[[paths]]\npath = "{P}/{n}"\n' for n in ('one', 'two', 'three')))
    put(P / 'guard.toml', f'daemon_toml = "{P}/daemon.toml"\n')
    put(P / 'paths.json', json.dumps({'REPO1': f'{P}/one', 'REPO2': f'{P}/two', 'REPO3': f'{P}/three', 'NOINDEX': f'{P}/plain', 'NOREPO': f'{P}/absent'}))
    script = Path(original) / 'crates/code-index-guard/tests/probes/run_probes.py'
    env = dict(os.environ, GUARD_PROBE_PATHS=f'{P}/paths.json', PYTHONDONTWRITEBYTECODE='1')
    for name, program in (('оригинал', ORIG), ('порт', PORT)):
        print('=====', name, flush=True)
        subprocess.run([sys.executable, script, program, P / 'guard.toml'], env=env)
    return 0


def known():
    R = WORK / 'known'; shutil.rmtree(R, ignore_errors=True)
    for n in ('app', 'a#b%20c?'):
        put(R / n / 'a.py', 'x=1\n'); index(R / n)
    one = lambda p: f'[[local]]\npath = "{p}"\n'
    read = lambda p: json.dumps({'tool_name': 'Read', 'tool_input': {'file_path': str(p)}}).encode()
    bash = lambda c, cwd=R / 'app': json.dumps({'tool_name': 'Bash', 'tool_input': {'command': c}, 'cwd': str(cwd)}).encode()
    app, file = one(R / 'app'), read(R / 'app/a.py')
    doubling = 'a0=xxxxxxxx; ' + ' '.join(f'a{i}=$a{i-1}$a{i-1};' for i in range(1, 20)) + ' grep x $a19'
    for name, config, data, args in (
        ('аргумент не в UTF-8', app, file, [b'\xff']),
        ('каталог с многобайтного знака', one('ёж'), bash('grep x ёж-2', '/'), []),
        ('каталог с # % ?', one(R / 'a#b%20c?'), read(R / 'a#b%20c?/a.py'), []),
        ('одиночная \\ в конфиге', 'daemon_toml = "C:\\Projects\\d"\n' + app, file, []),
        ('одинарные кавычки в конфиге', f"[[local]]\npath = '{R}/app'\n", file, []),
        ('команда 200 КиБ', app, bash('grep x ' + 'a ' * 100000), []),
        ('ввод 65 МиБ', app, file + b' ' * (65 << 20), []),
        ('удвоение переменной 19 раз', app, bash(doubling), []),
    ):
        put(R / 'guard.toml', config)
        for title, program in (('оригинал', ORIG), ('порт', PORT)):
            started = time.time(); r = run(program, args, data, {'CODE_INDEX_GUARD_CONFIG': str(R / 'guard.toml')})
            print(f'{name:32}{title:10}код {r[0]:3}, {"отказ" if b"deny" in r[1] else "пусто"}, {time.time() - started:.2f} с')
    shutil.rmtree(R)
    return 0


if __name__ == '__main__':
    modes = {f.__name__: f for f in (answers, journal, repo, probes, known)}
    if len(sys.argv) < 2 or sys.argv[1] not in modes:
        sys.exit(__doc__)
    sys.exit(1 if modes[sys.argv[1]](*sys.argv[2:]) else 0)
