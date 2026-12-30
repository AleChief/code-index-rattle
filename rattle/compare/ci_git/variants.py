"""Патчи при разных настройках репозитория против `git diff`.

    python3 variants.py PROBE ПАПКА СЕМЯ ПАР РЕПОЗИТОРИЙ...

В ПАПКЕ создаются голые клоны, которые берут объекты из исходных репозиториев. Каждому по
очереди задаются драйверы `diff=...` для всех файлов сразу, на своём языке и на чужих, и
настройки, от которых зависит текст патча. ONLY=часть_имени выбирает настройки.
"""
import os
import shutil
import subprocess
import sys

import cases

HERE = os.path.dirname(os.path.abspath(__file__))
DRIVERS = ("ada bash bibtex cpp csharp css dts elixir fortran fountain golang html java kotlin markdown matlab objc pascal "
           "perl php python ruby rust scheme tex").split()
OWN = '[diff "own"]\n\txfuncname = "^[ \\t]*((fn|def|static|Процедура|Функция)[ \\t].*)$"\n[diff "basic"]\n\tfuncname = "^\\\\(.*[a-z]\\\\)($"\n'
CONFIGS = {
    "algorithm=patience": "[diff]\n\talgorithm = patience\n",
    "algorithm=histogram": "[diff]\n\talgorithm = histogram\n",
    "algorithm=minimal": "[diff]\n\talgorithm = minimal\n",
    "indentHeuristic=false": "[diff]\n\tindentHeuristic = false\n",
    "interHunkContext=4": "[diff]\n\tinterHunkContext = 4\n",
    "noprefix": "[diff]\n\tnoprefix = true\n",
    "mnemonicPrefix": "[diff]\n\tmnemonicPrefix = true\n",
    "suppressBlankEmpty": "[diff]\n\tsuppressBlankEmpty = true\n",
    "renameLimit=5": "[diff]\n\trenameLimit = 5\n",
    "renames=copies": "[diff]\n\trenames = copies\n",
    "abbrev=12": "[core]\n\tabbrev = 12\n",
    "abbrev=no": "[core]\n\tabbrev = no\n",
    "quotePath": "[core]\n\tquotePath = true\n",
    "bigFileThreshold": "[core]\n\tbigFileThreshold = 20k\n",
}
ATTRIBUTES = {
    "own": "* diff=own\n",
    "basic": "* diff=basic\n",
    "binary": "*.c binary\n*.rs -diff\n*.bsl diff=nope\n*.md diff\n",
}


def main():
    probe, folder, seed, count = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2]), int(sys.argv[3]), sys.argv[4]
    os.makedirs(folder, exist_ok=True)
    total = 0
    for source in sys.argv[5:]:
        at = os.path.join(folder, source.rstrip("/").split("/")[-1])
        shutil.rmtree(at, ignore_errors=True)
        subprocess.run(["git", "clone", "-q", "--bare", "--shared", source, at], env=cases.ENV, check=True)
        with open(at + "/config") as config:
            plain = config.read() + OWN
        kinds = [("diff=" + name, "", f"* diff={name}\n") for name in DRIVERS]
        kinds += [(name, "", text) for name, text in ATTRIBUTES.items()]
        kinds += [(name, text, "") for name, text in CONFIGS.items()]
        for number, (name, config, attributes) in enumerate(kinds):
            if os.environ.get("ONLY", "") not in name:
                continue
            with open(at + "/config", "w") as out:
                out.write(plain + config)
            os.makedirs(at + "/info", exist_ok=True)
            with open(at + "/info/attributes", "w") as out:
                out.write(attributes)
            seen = subprocess.run([sys.executable, HERE + "/history.py", probe, at, "pairs", str(seed + number), count], capture_output=True).stdout.decode()
            last = seen.splitlines()[-1] if seen else "нет ответа"
            bad = not last.endswith("расхождений 0")
            total += bad
            print(name, seen.strip() if bad else last, flush=True)
    print("вариантов с расхождениями", total)


main()
