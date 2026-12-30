#!/usr/bin/env python3
"""fuzz.py MDCLASSES YAXUNIT РАБОЧАЯ_ПАПКА ОТ ДО — случайно испорченные выгрузки.

MDCLASSES и YAXUNIT — клоны 1c-syntax/mdclasses и bia-technologies/yaxunit: из их
небольших конфигураций mutate.py собирает выгрузку для каждого начального числа.
Нечётные числа — выгрузка Конфигуратора, чётные — EDT; с 1000 ещё и перестановки
папок и ссылки. Нужны те же переменные, что у compare.py. Выгрузки с расхождением
остаются в РАБОЧАЯ_ПАПКА/bad<число>.
"""
import collections, os, shutil, subprocess, sys
HERE = os.path.dirname(os.path.abspath(__file__))
M, Y, W = map(os.path.abspath, sys.argv[1:4])
X, E, S = M + "/src/test/resources/ext/designer/", M + "/src/test/resources/ext/edt/", M + "/src/test/resources/solutions/sol1/"
cf = lambda *names: [X + n + "/src/cf" for n in names]
edt = lambda *names: [E + n + "/configuration/src" for n in names]
SETS = {
 "xml": [cf("mdclasses", "mdclasses_ext", "mdclasses_3_27"), cf("mdclasses_ext", "mdclasses"), cf("mdclasses_3_18", "mdclasses_5_1", "mdclasses_3_25")],
 "edt": [edt("mdclasses", "mdclasses_ext"), [Y + "/fixtures/demo-configuration/src", Y + "/tests/src", S + "Расширение1/src"], edt("mdclasses_3_27", "mdclasses_5_1") + [S + "Расширение2/src"]],
}
NAMES = {0: "совпало", 1: "РАСХОЖДЕНИЕ", 2: "не конфигурация", 3: "СБОЙ"}
total, rows = collections.Counter(), collections.Counter()
for seed in range(int(sys.argv[4]), int(sys.argv[5])):
    mode = "xml" if seed % 2 else "edt"
    out = f"{W}/seed{seed}"
    subprocess.run([sys.executable, "-I", HERE + "/mutate.py", str(seed), mode, out, *SETS[mode][seed // 2 % 3]], check=True)
    r = subprocess.run([sys.executable, "-I", HERE + "/compare.py", out], capture_output=True, text=True)
    total[r.returncode] += 1
    count = {l.split()[0]: int(l.split()[2]) for l in r.stdout.splitlines() if " эталон " in l}
    rows.update(count)
    print(seed, mode, NAMES.get(r.returncode, "СБОЙ СВЕРКИ"), *count.values(), flush=True)
    if r.returncode in (0, 2): shutil.rmtree(out)
    else:
        print(r.stdout, r.stderr, flush=True)
        shutil.rmtree(f"{W}/bad{seed}", ignore_errors=True); os.rename(out, f"{W}/bad{seed}")
print("итого:", {NAMES.get(k, k): v for k, v in total.items()}, "строк эталона:", dict(rows))
sys.exit(1 if set(total) - {0, 2} else 0)
