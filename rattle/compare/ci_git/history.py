"""История, сравнения и объекты порта против программы `git`.

    python3 history.py PROBE РЕПОЗИТОРИЙ objects
    python3 history.py PROBE РЕПОЗИТОРИЙ log|fields [НАЧАЛО [ПУТЬ...]]
    python3 history.py PROBE РЕПОЗИТОРИЙ status|numstat|patch|patch-R [НАЧАЛО [КОНТЕКСТ]]
    python3 history.py PROBE РЕПОЗИТОРИЙ paths СЕМЯ ЧИСЛО
    python3 history.py PROBE РЕПОЗИТОРИЙ pairs СЕМЯ ЧИСЛО

`status`, `numstat`, `patch` и `patch-R` сравнивают каждый коммит с его первым родителем:
`-R` — с `--find-renames`, без неё — как настроено в репозитории. `paths` — история случайных
путей и масок, `pairs` — патчи между случайными коммитами.
"""
import hashlib
import os
import random
import subprocess
import sys

import cases

FORMATS = {
    "patch": ["-p"],
    "patch-R": ["-p", "--find-renames"],
    "status": ["--name-status", "-z", "--find-renames"],
    "numstat": ["--numstat", "-z", "--find-renames"],
}
OFF = ["--no-ext-diff", "--no-textconv"]


class Compare:
    def __init__(self, probe, repo):
        self.probe, self.repo = probe, repo
        self.name = repo.rstrip("/").split("/")[-1]

    def git(self, *args, data=None):
        return subprocess.run(["git", "-C", self.repo, "-c", "core.quotepath=false", *args], env=cases.ENV, input=data, capture_output=True)

    def port(self, command, *args, data=None):
        return subprocess.run([self.probe, command, self.repo, *args], env=cases.ENV, input=data, capture_output=True)

    def objects(self):
        """Все объекты потоком: сравниваются построчные хеши, чтобы не держать их в памяти."""
        sums = []
        for command in (["git", "-C", self.repo, "cat-file", "--batch-all-objects", "--batch"], [self.probe, "all", self.repo]):
            process = subprocess.Popen(command, env=cases.ENV, stdout=subprocess.PIPE)
            found = {}
            while head := process.stdout.readline():
                parts = head.split()
                body = process.stdout.read(int(parts[2]) + 1) if len(parts) == 3 else b""
                found[parts[0]] = (b" ".join(parts[1:]), hashlib.sha256(body).digest())
            process.wait()
            sums.append(found)
        bad = sum(sums[0].get(k) != sums[1].get(k) for k in set(sums[0]) | set(sums[1]))
        print(self.name, "объектов", len(sums[0]), "расхождений", bad)

    def log(self, mode, start, paths):
        form = "%H" if mode == "log" else "%H%x1f%h%x1f%cI%x1f%an%x1f%s"
        want = self.git("log", "--format=" + form, start, "--", *paths)
        got = self.port(mode, start, *paths)
        if want.returncode or got.returncode:
            # Отказ git на негодной маске порт обязан повторить.
            return 0, int((want.returncode == 0) != (got.returncode == 0))
        a, b = want.stdout.split(b"\n"), got.stdout.split(b"\n")
        bad = [(x, y) for x, y in zip(a, b) if x != y]
        for x, y in bad[:1]:
            print("  git: ", x[:200])
            print("  порт:", y[:200])
        return len(a) - 1, len(bad) + abs(len(a) - len(b))

    def paths(self, seed, count):
        rnd = random.Random(seed)
        maker = cases.Cases([], rnd)
        facts = cases.Facts("x", self.repo)
        commits = bad = 0
        for _ in range(count):
            commit = rnd.choice(facts.commits)
            path = maker.path(facts, commit)
            if "\0" in path or not path:
                continue
            seen, wrong = self.log("log", commit, [path])
            commits += seen
            bad += bool(wrong)
            if wrong:
                print("ПУТЬ", path, commit)
        print(self.name, "запросов истории", count, "коммитов", commits, "расхождений", bad)

    def patches(self, mode, start, context):
        form = FORMATS[mode] + (["-U" + context] if mode.startswith("patch") else [])
        want = self.git("log", "--format=%x00%x01%H", "--diff-merges=first-parent", *OFF, *form, start, "--")
        got = self.port("stream", start, context, mode)
        if want.returncode or got.returncode:
            sys.exit(f"git {want.stderr[:300]} порт {got.stderr[-600:]}")
        roots = set(self.git("rev-list", "--max-parents=0", start).stdout.split())
        a, b = split(want.stdout, mode), split(got.stdout, mode)
        done = bad = files = 0
        for commit, text in a.items():
            if commit in roots:
                continue
            done += 1
            files += text.count(b"diff --git ") if mode.startswith("patch") else text.count(b"\0")
            if b.get(commit) != text:
                bad += 1
                report(commit, text, b.get(commit), bad)
        order = "совпал" if list(a) == list(b) else "РАЗНЫЙ"
        print(self.name, mode, "контекст", context, "коммитов", done, "файлов", files, "расхождений", bad, "порядок", order, flush=True)

    def pairs(self, seed, count):
        rnd = random.Random(seed)
        commits = self.git("rev-list", "--all").stdout.decode().split()
        lines = [f"{rnd.choice(commits)} {rnd.choice(commits)}" for _ in range(count)]
        bad = files = 0
        for context in ("3", "0"):
            got = split(self.port("pairs", "patch-R", context, data="\n".join(lines).encode()).stdout, "patch", 81)
            for line in dict.fromkeys(lines):
                want = self.git("diff", "-U" + context, "--find-renames", "--relative", *OFF, *line.split()).stdout
                files += want.count(b"diff --git ")
                if got.get(line.encode()) != want:
                    bad += 1
                    report(line.encode(), want, got.get(line.encode()), bad)
        print(self.name, "пар коммитов", count, "файлов", files, "расхождений", bad)


def split(data, mode, width=40):
    out = {}
    for chunk in data.split(b"\0\x01")[1:]:
        head, body = chunk[:width], chunk[width + 1:]
        # `git log -z` ставит между коммитами лишние нули.
        out[head] = body.lstrip(b"\n") if mode.startswith("patch") else chunk[width:].strip(b"\0\n")
    return out


def report(key, want, got, number):
    if number > 3:
        return
    print("РАЗНИЦА", key.decode(), len(want), None if got is None else len(got))
    for x, y in zip(want.split(b"\n"), (got or b"").split(b"\n")):
        if x != y:
            print("  git: ", x[:200])
            print("  порт:", y[:200])
            break


def main():
    compare, mode, rest = Compare(os.path.abspath(sys.argv[1]), sys.argv[2]), sys.argv[3], sys.argv[4:]
    if mode == "objects":
        compare.objects()
    elif mode in ("paths", "pairs"):
        getattr(compare, mode)(int(rest[0]), int(rest[1]))
    elif mode in FORMATS:
        compare.patches(mode, rest[0] if rest else "HEAD", rest[1] if len(rest) > 1 else "3")
    else:
        done, bad = compare.log(mode, rest[0] if rest else "HEAD", rest[1:])
        print(compare.name, mode, *rest[1:], "коммитов", done, "расхождений", bad, flush=True)


main()
