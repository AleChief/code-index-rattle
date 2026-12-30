"""Наращивает мини-базу 1С: много модулей со сквозными вызовами и история случайных правок.
synth_1c.py ПАПКА СЕМЯ КОММИТОВ — папка с git-репозиторием, созданная только для проверки."""
import os, random, re, subprocess, sys
root, seed, count = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
rnd = random.Random(seed)
env = dict(os.environ, GIT_CONFIG_GLOBAL="/dev/null", GIT_AUTHOR_NAME="Автор", GIT_AUTHOR_EMAIL="a@b", GIT_COMMITTER_NAME="К", GIT_COMMITTER_EMAIL="a@b")
def git(*a, t=None):
    e = dict(env)
    if t: e["GIT_AUTHOR_DATE"] = e["GIT_COMMITTER_DATE"] = "%d +0300" % t
    subprocess.run(["git", "-C", root, *a], env=e, check=True, capture_output=True)
MODS = ["Общий%d" % i for i in range(8)]
state = {}   # путь модуля -> список (имя, строки, экспорт)
def other():
    m = rnd.choice(MODS); fs = state.get(module(m)) or [("Нет", [], 1)]
    return f"{m}.{rnd.choice(fs)[0]}"
def module(m): return f"CommonModules/{m}/Ext/Module.bsl"
N = [0]
def proc(local=()):
    N[0] += 1
    name = rnd.choice(["Рассчитать%d", "Заполнить%d", "Проверить%d", "Run%d"]) % (N[0] if rnd.random() < .8 else rnd.randrange(1, 9))
    body = []
    for _ in range(rnd.randrange(1, 5)):
        x = rnd.random()
        if x < .5: body.append("    " + other() + "();")
        elif x < .7 and local: body.append("    " + rnd.choice(local) + "();")
        elif x < .8: body.append('    Выполнить("Рассчитать1()");')
        else: body.append("    А = %d; // %s" % (rnd.randrange(99), rnd.choice(["заметка", "note"])))
    return (name, body, rnd.random() < .8)
def text(fs):
    out = [] if rnd.random() < .7 else ["// Заголовок модуля", ""]
    for n, b, e in fs:
        kind = "Процедура"
        out += [f"{kind} {n}(){' Экспорт' if e else ''}", *b, f"Конец{'П'}роцедуры", ""]
    return "\r\n".join(out) if seed % 2 else "\n".join(out)
def write(path, data):
    full = os.path.join(root, path); os.makedirs(os.path.dirname(full), exist_ok=True)
    open(full, "w", newline="").write(data)
def save(path): write(path, text(state[path]))
HEAD = '<?xml version="1.0" encoding="UTF-8"?>\n'
def config():
    write("Configuration.xml", HEAD + "<MetaDataObject><Configuration><ChildObjects>\n  <Catalog>Customer</Catalog>\n  <Catalog>Product</Catalog>\n  <Document>SalesOrder</Document>\n" + "".join(f"  <CommonModule>{m}</CommonModule>\n" for m in MODS + ["OrderService"]) + "  <AccumulationRegister>Stock</AccumulationRegister>\n  <EventSubscription>OrderWriteSubscription</EventSubscription>\n  <EventSubscription>Подписка1</EventSubscription>\n  <ScheduledJob>Задание1</ScheduledJob>\n  <Report>Sales</Report>\n</ChildObjects></Configuration></MetaDataObject>\n")
def bindings():
    sub = other(); job = other()
    write("EventSubscriptions/Подписка1.xml", HEAD + f'<MetaDataObject xmlns:v8="http://v8.1c.ru/8.3/data/core">\n  <EventSubscription><Properties><Name>Подписка1</Name>\n    <Source><Type><v8:Type>cfg:DocumentRef.SalesOrder</v8:Type></Type></Source>\n    <Event>OnWrite</Event><Handler>CommonModule.{sub}</Handler>\n  </Properties></EventSubscription>\n</MetaDataObject>\n')
    write("ScheduledJobs/Задание1.xml", HEAD + f'<MetaDataObject><ScheduledJob uuid="job1"><Properties><Name>Задание1</Name>\n  <MethodName>CommonModule.{job}</MethodName><Use>true</Use></Properties></ScheduledJob></MetaDataObject>\n')
FORM = "Documents/SalesOrder/Forms/OrderForm/Ext/Form/Module.bsl"
def form():
    fs = state[FORM]
    write("Documents/SalesOrder/Forms/OrderForm/Ext/Form.xml", HEAD + '<Form uuid="order-form"><Events>\n' + "".join(f'  <Event name="{e}">{n[0]}</Event>\n' for e, n in zip(["OnOpen", "OnCreateAtServer", "BeforeClose"], fs)) + "</Events></Form>\n")
OBJ = "Documents/SalesOrder/Ext/ObjectModule.bsl"
LAY = ["base/Documents/Заказ/Ext/ObjectModule.bsl", "base/Неведомое/Х/a.bsl", "extensions/Расширение1/CommonModules/О/Ext/Module.bsl", "External/Обработка1/Module.bsl", "docs/заметки.md", "base/Catalogs/Товары/Forms/Ф/Ext/Form/Module.bsl"]
def edit():
    x = rnd.random(); path = rnd.choice(list(state)); fs = state[path]
    local = [f[0] for f in fs]
    if x < .3: fs.insert(rnd.randrange(len(fs) + 1), proc(local))
    elif x < .4 and len(fs) > 1: fs.pop(rnd.randrange(len(fs)))
    elif x < .7: i = rnd.randrange(len(fs)); n, b, e = fs[i]; b = list(b); b.insert(rnd.randrange(len(b) + 1), "    " + other() + "();"); fs[i] = (n, b, e)
    elif x < .8: rnd.shuffle(fs)
    elif x < .9: i = rnd.randrange(len(fs)); n, b, e = fs[i]; fs[i] = (rnd.choice([n.upper(), n + "Х", "Run1"]), b, e)
    else: i = rnd.randrange(len(fs)); n, b, e = fs[i]; fs[i] = (n, b[1:] + ["    // конец"], e)
    save(path)
    if path == FORM: form()
for m in MODS: state[module(m)] = []
for m in MODS:
    for _ in range(rnd.randrange(3, 9)): state[module(m)].append(proc([f[0] for f in state[module(m)]]))
state[FORM] = [("OnOpen", ["    OrderService.ProcessOrder();"], 0)] + [proc() for _ in range(3)]
state[OBJ] = [("BeforeWrite", ["    " + other() + "();"], 0), ("ОбработкаПроведения", ["    " + other() + "();"], 0)]
for p in state: save(p)
config(); bindings(); form()
t = 1700000000
git("add", "-A"); git("commit", "-q", "-m", "основа", t=t)
for n in range(count):
    for _ in range(rnd.choice([1, 1, 2, 4, 10])): edit()
    if rnd.random() < .3: bindings()
    if rnd.random() < .4:
        p = rnd.choice(LAY)
        if os.path.exists(os.path.join(root, p)) and rnd.random() < .3: os.remove(os.path.join(root, p))
        else: write(p, text([proc() for _ in range(rnd.randrange(1, 5))]))
    if rnd.random() < .1: write("docs/bin.bsl", "\0двоичный%d" % n)
    if rnd.random() < .12:
        fs = [p for p in LAY if os.path.exists(os.path.join(root, p))]
        if fs: p = rnd.choice(fs); q = "extensions/Расширение%d/%s" % (rnd.randrange(3), os.path.basename(p)); os.makedirs(os.path.dirname(os.path.join(root, q)), exist_ok=True); os.replace(os.path.join(root, p), os.path.join(root, q))
    t += rnd.randrange(100, 90000)
    git("add", "-A"); git("commit", "-q", "--allow-empty", "-m", f"правка {n}", t=t)
