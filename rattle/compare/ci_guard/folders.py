"""Каталоги для сверки: индексирует их оригинал, индекс порта получается из той же базы или от самого порта."""
import json, os, shutil, sqlite3, subprocess, time
from pathlib import Path

ORIG, PORT, INDEXER, CONVERTER, SERVER, WORK = [Path(os.environ.get(n, '/нет')).resolve() for n in ('ORIG', 'PORT', 'INDEXER', 'CONVERTER', 'SERVER', 'WORK')]
F = WORK / 'folders'

def put(p, text='x\n'):
    p = Path(p); p.parent.mkdir(parents=True, exist_ok=True)
    p.write_bytes(text if isinstance(text, bytes) else text.encode())

def index(root, mode='convert'):
    """convert — индекс порта из базы оригинала, nolist — он же без списка файлов, build — строит ci_index,
    server — команда `index` сервера порта, как у пользователя."""
    (WORK / 'home').mkdir(exist_ok=True)
    env = dict(os.environ, HOME=str(WORK / 'home'), RAYON_NUM_THREADS='1')
    r = subprocess.run([INDEXER, 'index', str(root)], env=env, capture_output=True, text=True)
    assert r.returncode == 0, r.stderr[-2000:]
    d = Path(root) / '.code-index'
    for n in ('index.lock', 'index.lock.lck'): (d / n).unlink(missing_ok=True)
    # Журнал WAL — в основной файл, чтобы база не менялась от чтений.
    c = sqlite3.connect(d / 'index.db'); c.execute('PRAGMA wal_checkpoint(TRUNCATE)'); c.close()
    if mode == 'server':
        subprocess.run([SERVER, 'index', str(root)], env=env, capture_output=True, check=True)
        for n in ('index.rattle.lock', 'index.rattle.lock.lck'): (d / n).unlink(missing_ok=True)
        return
    how = ['build', str(root), d / 'index.rattle'] if mode == 'build' else ['convert', d / 'index.db', d / 'index.rattle', str(root)]
    subprocess.run([CONVERTER, *how], check=True)
    if mode == 'nolist': (d / 'index.rattle.files').unlink()

def make(mode):
    shutil.rmtree(F, ignore_errors=True)
    A=F/'app'
    put(A/'Cargo.toml','[package]\nname = "app"\n'); put(A/'Cargo.lock','# lock\n'); put(A/'.gitignore','target\n'); put(A/'.env','X=1\n')
    put(A/'Dockerfile','FROM x\n'); put(A/'README.md','# Док\n'); put(A/'src/main.rs','fn main() {}\n'*30)
    put(A/'src/lib.rs','pub fn kv() {}\n'); put(A/'src/readme.MD','x\n'); put(A/'src/a b.rs','fn a() {}\n'); put(A/'src/big.rs','// '+'x'*70+'\n'); 
    put(A/'src/fresh.rs','fn fresh() {}\n'); put(A/'src/gone.rs','fn gone() {}\n')
    put(A/'base/Documents/ЗаказКлиента/Ext/ObjectModule.bsl','Процедура Тест()\nКонецПроцедуры\n'); put(A/'base/Ёлка/файл с пробелом.md','текст\n')
    put(A/'page.html','<html><body>x</body></html>\n'); put(A/'img/logo.png',b'\x89PNG\0\0'); put(A/'data/form.svg','<svg/>\n'); put(A/'data/conf.yaml','a: 1\n')
    put(A/'target/release/app','bin'); put(A/'target/release/notes.md','x\n'); put(A/'node_modules/m/index.js','x\n'); put(A/'.venv/Lib/a.py','x=1\n')
    put(A/'tests/report_run_2026.json','{}\n'); put(A/'tests/test_a.py','def test(): pass\n'); put(A/'skipme/x.py','x=1\n')
    put(A/"src/it's.rs",'fn q() {}\n'); put(A/'src/sub/deep/mod.rs','fn deep() {}\n')
    put(A/'.code-index/config.json',json.dumps({'exclude_dirs':['skipme','ПропуститьМеня'],'exclude_file_patterns':['*_run_*.json','*.tmp'],'max_code_file_size_bytes':600}))
    put(A/'src/over.rs','fn over() {}\n'*100)
    put(A/'big.html','<p>x</p>\n'*200)
    index(A, mode)
    put(A/'src/fresh.rs','fn fresh() { 1 }\n'); t=time.time()+60; os.utime(A/'src/fresh.rs',(t,t)); (A/'src/gone.rs').unlink()
    put(A/'src/new.rs','fn new() {}\n')
    # Вложенный каталог со своим индексом, соседи с похожим именем
    I=A/'inner'; put(I/'src/in.go','package in\n'); index(I, mode)
    B=F/'app-guard'; put(B/'main.py','x=1\n'); index(B, mode)
    C=F/'Проекты/Мой репо'; put(C/'src/Модуль.bsl','Процедура А()\nКонецПроцедуры\n'); put(C/'опись.md','x\n'); index(C, mode)
    N=F/'noindex_repo'; put(N/'a.py','x=1\n')            # в конфиге есть, индекса нет
    D=F/'stopped'; put(D/'a.py','x=1\n'); index(D, mode); [put(D/'.code-index'/n,'') for n in ('index.lock.lck','index.rattle.lock.lck')]
    E=F/'crashed'; put(E/'a.py','x=1\n'); index(E, mode)
    for n in ('index.lock.lck','index.rattle.lock.lck','index.lock','index.rattle.lock'): put(E/'.code-index'/n,'1')
    L=F/'live'; put(L/'a.py','x=1\n'); index(L, mode)          # блокировку держит compare.py
    for n in ('index.lock.lck','index.rattle.lock.lck','index.lock','index.rattle.lock'): put(L/'.code-index'/n,'1')
    X=F/'corrupt'; put(X/'a.py','x=1\n'); index(X, mode); put(X/'.code-index/index.db',b'not a db'*100); put(X/'.code-index/index.rattle',b'nope'); (X/'.code-index/index.rattle.files').unlink(missing_ok=True)
    U=F/'outside'; put(U/'readme.txt'); put(U/'src/z.py','x=1\n'); put(F/'home/proj/a.py','x\n'); put(F/'src/x.py')
    put(F/'daemon.toml','\n'.join(f'[[paths]]\npath = "{p}"\nalias = "{a}"\n' for p,a in [(A,'app'),(B,'guard'),(C,'Мой'),(D,'stopped'),(E,'crashed')]) + f'\n[[paths]]\npath = "{L}/"\n')
    put(F/'guard.toml',f'daemon_toml = "{F}/daemon.toml"\n\n[[local]]\npath = "{N}"\nalias = "no index"\n\n[[local]]\npath = "{X}"\n\n[[local]]\npath = "{I}"\nalias = "inner"\n[[local]]\npath = "{A}"\nalias = "дубль"\n')
