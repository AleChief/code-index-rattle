#!/usr/bin/env python3
"""stable.py НАЧАЛО СКОЛЬКО СПИСОК.txt: проверка без эталона. Порт на файле и на его копии со вставками из comments.py
обязан найти одни и те же имена. Для BSL вставки код не ломают, поэтому расхождений быть не должно; в остальных
языках вставка может попасть внутрь `=>` или комментария `///`, и такие пары надо смотреть глазами."""
import json, os, random, re, subprocess, sys, tempfile
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__))); sys.dont_write_bytecode = True
import comments
NOTE = re.compile(r'/\*(?:/\*.*?\*/|.)*?\*/|//[^\n]*|#[^\n]*|\s+', re.S)
PORT = os.environ.get('PORT', 'port')
norm = lambda text: None if text is None else NOTE.sub('', text)

def shape(r):  # у вызова — только имя: приёмник многострочной цепочки оригинал сокращает до `()`
    return ([('F', f['name'], norm(f['qualified_name']), f['override_target']) for f in r['functions']] +
            [('C', norm(c['name'])) for c in r['classes']] + [('V', norm(v['name'])) for v in r['variables']] +
            [('I', norm(m['module'])) for m in r['imports']] + [('L', c['caller'], c['callee'].rsplit('.', 1)[-1]) for c in r['calls']])

if __name__ == '__main__':
    random.seed(sys.argv[1]); comments.PRE = []  # случайные `#Если` меняют смысл кода
    files = [x for x in open(sys.argv[3]).read().split('\n') if x and os.path.isfile(x) and 0 < os.path.getsize(x) < 60000]
    files = random.sample(files, min(int(sys.argv[2]), len(files))); bad = 0
    for at in range(0, len(files), 200):
        with tempfile.TemporaryDirectory(dir='.') as folder:
            names = []
            for i, path in enumerate(files[at:at + 200]):
                ext = path.rsplit('.', 1)[-1].lower(); kind = comments.SAME.get(ext, ext)
                text = open(path, 'rb').read().decode(errors='replace').replace('\r\n', '\n')
                for tail, value in (('a', text), ('b', comments.change(text, kind, random.choice([0.003, 0.01, 0.03, 0.1])))):
                    names.append(os.path.join(folder, f'{i}{tail}.{ext}')); open(names[-1], 'w', encoding='utf-8', newline='').write(value)
            out = [json.loads(x) for x in subprocess.run([PORT] + names, capture_output=True, text=True, check=True).stdout.split('\n') if x]
            for i, path in enumerate(files[at:at + 200]):
                a, b = shape(out[2 * i]), shape(out[2 * i + 1])
                if a != b:
                    bad += 1; print(path, [x for x in a if x not in b][:3], [x for x in b if x not in a][:3])
    print('пар', len(files), 'разошлось', bad)
