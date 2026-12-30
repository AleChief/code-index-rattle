"""Синтетический репозиторий: случайные правки, переименования, слияния."""
import os, random, subprocess, sys

target, seed, count = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
rnd = random.Random(seed)
env = dict(os.environ, GIT_CONFIG_GLOBAL="/dev/null", GIT_CONFIG_NOSYSTEM="1",
           GIT_AUTHOR_NAME="T", GIT_AUTHOR_EMAIL="t@e", GIT_COMMITTER_NAME="T",
           GIT_COMMITTER_EMAIL="t@e")

def git(*args, data=None, check=True, **extra):
    e = dict(env, **extra)
    return subprocess.run(["git", "-C", target, *args], input=data, env=e, check=check,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE).stdout

os.makedirs(target)
subprocess.run(["git", "init", "-q", "-b", "main", target], env=env, check=True)

WORDS = "alpha beta gamma delta value result index count если тогда процедура функция возврат".split()
DIRS = ["", "src/", "src/deep/er/", "Документы/Продажи/Ext/", "docs/", "CommonModules/Общий/Ext/", "a b/"]
NAMES = ["main", "lib", "Модуль", "ObjectModule", "util", "с пробелом", "x", "README", "тест-1", "[br]", "st*r", 'q"uote', "tab\there", "back\\slash"]
EXTS = [".c", ".py", ".bsl", ".txt", ".rs", ".md", ".bin", "", ".java", ".h"]

def line(indent=None):
    n = rnd.randint(0, 6)
    ind = " " * (4 * rnd.randint(0, 3)) if rnd.random() < .8 else "\t" * rnd.randint(0, 3)
    return ind + " ".join(rnd.choice(WORDS) for _ in range(n))

def func():
    name = rnd.choice(WORDS[:8]) + str(rnd.randint(0, 99))
    kind = rnd.randint(0, 4)
    body = [("    " if kind else "\t") + rnd.choice(WORDS) + " = " + str(rnd.randint(0, 9)) + ";" for _ in range(rnd.randint(1, 8))]
    if rnd.random() < .5:
        body.insert(rnd.randint(0, len(body)), "")
    if kind == 0:
        return ["int " + name + "(void)", "{"] + body + ["}", ""]
    if kind == 1:
        return ["def " + name + "(a, b):"] + body + ["    return a", "", ""]
    if kind == 2:
        return ["Процедура " + name + "(А, Б) Экспорт", ""] + body + ["", "КонецПроцедуры", ""]
    if kind == 3:
        return ["fn " + name + "() {"] + body + ["}", ""]
    return ["class " + name + " {", "    void run() {"] + body + ["    }", "}", ""]

def new_text():
    lines = []
    for _ in range(rnd.randint(0, 12)):
        lines += func() if rnd.random() < .7 else [line() for _ in range(rnd.randint(1, 6))]
    return lines

class File:
    def __init__(self, lines, eol="\n", last=True, raw=None, mode="100644"):
        self.lines, self.eol, self.last, self.raw, self.mode = lines, eol, last, raw, mode
    def data(self):
        if self.raw is not None:
            return self.raw
        s = self.eol.join(self.lines)
        if self.last and self.lines:
            s += self.eol
        return s.encode()
    def copy(self):
        return File(list(self.lines), self.eol, self.last, self.raw, self.mode)

def new_file():
    r = rnd.random()
    if r < .06:
        return File([], raw=bytes(rnd.randrange(256) for _ in range(rnd.randint(1, 3000))) + b"\0x")
    if r < .09:
        return File([], raw=rnd.choice(["lib.c", "../main.py", "тест"]).encode(), mode="120000")
    if r < .11:
        return File([], raw=bytes(rnd.choice(b"ab\r\n\xff") for _ in range(rnd.randint(0, 200))))
    if r < .13:
        return File([])
    f = File(new_text(), "\r\n" if rnd.random() < .2 else "\n", rnd.random() < .85)
    if rnd.random() < .1:
        f.mode = "100755"
    return f

def edit(f):
    if f.raw is not None:
        if f.mode == "120000":
            f.raw += b"x"
        elif f.raw and rnd.random() < .7:
            b = bytearray(f.raw)
            for _ in range(rnd.randint(1, 20)):
                b[rnd.randrange(len(b))] = rnd.randrange(256)
            f.raw = bytes(b)
        else:
            f.raw += b"tail\n"
        return
    for _ in range(rnd.randint(1, 4)):
        r, n = rnd.random(), len(f.lines)
        at = rnd.randint(0, n)
        if r < .25:
            f.lines[at:at] = func()
        elif r < .45:
            f.lines[at:at] = [line() for _ in range(rnd.randint(1, 3))]
        elif r < .65 and n:
            del f.lines[at:at + rnd.randint(1, 8)]
        elif r < .8 and n:
            i = rnd.randrange(n)
            f.lines[i] = f.lines[i] + rnd.choice([" ", "x", " // да", ";"])
        elif r < .86 and n > 4:
            a = rnd.randrange(n); b = min(n, a + rnd.randint(1, 10)); part = f.lines[a:b]
            del f.lines[a:b]; at = rnd.randint(0, len(f.lines)); f.lines[at:at] = part
        elif r < .9 and n > 2:
            a = rnd.randrange(n); part = f.lines[a:a + rnd.randint(1, 6)]
            f.lines[at:at] = part
        elif r < .93:
            f.eol = "\r\n" if f.eol == "\n" else "\n"
        elif r < .97:
            f.last = not f.last
        elif n:
            i = rnd.randrange(n)
            f.lines[i] = "    " + f.lines[i]

def path():
    return rnd.choice(DIRS) + rnd.choice(NAMES) + (str(rnd.randint(1, 5)) if rnd.random() < .6 else "") + rnd.choice(EXTS)

def clashes(files, p):
    parts = p.split("/")
    if any("/".join(parts[:i]) in files for i in range(1, len(parts))):
        return True
    return any(q.startswith(p + "/") for q in files)

def change(files):
    for _ in range(rnd.choice([1, 1, 1, 2, 3, 5])):
        r = rnd.random()
        keys = sorted(files)
        if r < .2 or not keys:
            p = path()
            if not clashes(files, p):
                files[p] = new_file()
        elif r < .65:
            p = rnd.choice(keys); f = files[p].copy(); edit(f); files[p] = f
        elif r < .72:
            del files[rnd.choice(keys)]
        elif r < .84:
            p = rnd.choice(keys); q = path(); f = files.pop(p)
            if clashes(files, q) or q in files:
                files[p] = f
                continue
            if rnd.random() < .6:
                f = f.copy(); edit(f)
            files[q] = f
        elif r < .88:
            p = rnd.choice(keys); q = path()
            if not clashes(files, q):
                files[q] = files[p].copy()
        elif r < .92:
            p = rnd.choice(keys); f = files[p].copy()
            if f.mode != "120000":
                f.mode = "100755" if f.mode == "100644" else "100644"
            files[p] = f
        elif r < .94:
            p = rnd.choice(keys); files[p] = new_file()
        elif r < .97:
            d = rnd.choice(DIRS[1:]); n = rnd.choice(DIRS[1:])
            if d != n:
                for p in [k for k in keys if k.startswith(d)]:
                    q = n + p[len(d):]
                    if not clashes(files, q):
                        files[q] = files.pop(p)
        else:
            a, b = rnd.choice(keys), rnd.choice(keys)
            files[a], files[b] = files[b], files[a]

out = bytearray()
marks = {}
nmark = 0
def blob(data):
    global nmark
    if data not in marks:
        nmark += 1
        marks[data] = nmark
        out.extend(b"blob\nmark :%d\ndata %d\n" % (nmark, len(data)) + data + b"\n")
    return marks[data]

def quote(p):
    b = p.encode()
    if any(c < 32 or c in b'"\\' for c in b):
        return b'"' + b"".join(b"\\%03o" % c if c < 32 or c in b'"\\' else bytes([c]) for c in b) + b'"'
    return b

branches = {"main": ({}, None)}
clock = 1500000000
commits = []
PEOPLE = ["Иван Петров <ivan@example.com>", "Ann <a@b>", "  Spaced Name  <s@x>", "O'Neil \"q\" <>", "single <x@y>"]
gitlink = None
for number in range(count):
    name = rnd.choice(sorted(branches))
    if rnd.random() < .06 and len(branches) < 8:
        new = "topic/%d" % number
        branches[new] = branches[name]
        name = new
    files, parent = branches[name]
    files = dict(files)
    merge = []
    if parent is not None and rnd.random() < .15:
        others = [b for b in sorted(branches) if branches[b][1] not in (None, parent)]
        rnd.shuffle(others)
        for o in others[:rnd.choice([1, 1, 1, 2])]:
            if branches[o][1] in merge:
                continue
            merge.append(branches[o][1])
            for p, f in branches[o][0].items():
                if rnd.random() < .5 and not clashes(files, p):
                    files[p] = f
    if not merge or rnd.random() < .3:
        change(files)
    if rnd.random() < .02:
        change(files)
    clock += rnd.choice([0, 0, 1, 60, 3600, 86400, -7200, 500000])
    entries = []
    for p, f in sorted(files.items()):
        entries.append((p, f.mode, blob(f.data())))
    nmark += 1
    msg = rnd.choice(["Правка %d", "fix %d\n\nLong body\n", "\n\n  leading %d  \nsecond line\n\nbody", "", "one %d\ntwo\nthree\n", "feat(x): %d\r\n\r\nbody\r\n", "WIP %d"])
    if "%d" in msg:
        msg = msg % number
    enc = b""
    raw = msg.encode()
    r = rnd.random()
    if r < .04:
        enc, raw = b"encoding cp1251\n", msg.encode("cp1251")
    elif r < .06:
        enc, raw = b"encoding KOI8-R\n", msg.encode("koi8-r")
    elif r < .07:
        enc, raw = b"encoding x-unknown\n", msg.encode("cp1251")
    tz = rnd.choice(["+0300", "+0000", "-0530", "+1345", "-0000", "+0530"])
    out.extend(b"commit refs/heads/%s\nmark :%d\n" % (name.encode(), nmark))
    who = rnd.choice(PEOPLE)
    out.extend(b"author %s %d %s\n" % (who.strip().encode() if who[0] == " " else who.encode(), clock - 5, tz.encode()))
    out.extend(b"committer Bot <bot@x> %d %s\n" % (clock, rnd.choice([tz, "+0300"]).encode()))
    out.extend(enc + b"data %d\n" % len(raw) + raw + b"\n")
    if parent is not None:
        out.extend(b"from :%d\n" % parent)
    for m in merge:
        out.extend(b"merge :%d\n" % m)
    out.extend(b"deleteall\n")
    for p, mode, m in entries:
        out.extend(b"M %s :%d " % (mode.encode(), m) + quote(p) + b"\n")
    if rnd.random() < .05 or gitlink:
        if gitlink is None or rnd.random() < .1:
            gitlink = "%040x" % rnd.getrandbits(160)
        if rnd.random() < .95:
            out.extend(b"M 160000 %s vendor/sub\n" % gitlink.encode())
        else:
            gitlink = None
    out.extend(b"\n")
    branches[name] = (files, nmark)
    commits.append(nmark)
out.extend(b"done\n")
git("fast-import", "--quiet", "--done", data=bytes(out))

# Теги, следящие ветки, журналы.
heads = git("rev-list", "--all").decode().split()
for i in range(12):
    c = rnd.choice(heads)
    if i % 3 == 0:
        git("tag", "light%d" % i, c)
    else:
        git("tag", "-a", "-m", "tag %d" % i, "ann%d" % i, c)
git("tag", "-a", "-m", "nested", "nested", "ann1")
git("tag", "-a", "-m", "tree", "tagtree", "ann1^{tree}")
git("update-ref", "refs/tags/same", heads[3])
git("update-ref", "refs/heads/same", heads[7])
git("update-ref", "refs/heads/abcd", heads[5])
git("update-ref", "refs/remotes/origin/main", heads[11])
git("update-ref", "refs/remotes/origin/topic", heads[12])
git("symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main")
git("config", "remote.origin.url", "https://example.com/x")
git("config", "remote.origin.fetch", "+refs/heads/*:refs/remotes/origin/*")
git("config", "branch.main.remote", "origin")
git("config", "branch.main.merge", "refs/heads/main")
git("config", "branch.same.remote", ".")
git("config", "branch.same.merge", "refs/heads/main")
git("config", "core.logallrefupdates", "true")
t = 1600000000
for i in range(8):
    c = rnd.choice(heads)
    t += rnd.choice([10, 86400, 864000])
    git("update-ref", "-m", "move %d" % i, "refs/heads/abcd", c, GIT_COMMITTER_DATE="%d +0000" % t)
for b in ["same", "abcd", "main", heads[2], "main"]:
    t += 5000
    cur = git("symbolic-ref", "-q", "--short", "HEAD", check=False).decode().strip() or git("rev-parse", "HEAD").decode().strip()
    if len(b) == 40:
        git("update-ref", "--no-deref", "-m", "checkout: moving from %s to %s" % (cur, b), "HEAD", b, GIT_COMMITTER_DATE="%d +0000" % t)
    else:
        with open(os.path.join(target, ".git", "logs", "HEAD"), "a") as f:
            f.write("%s %s T <t@e> %d +0000\tcheckout: moving from %s to %s\n" % (git("rev-parse", "HEAD").decode().strip(), git("rev-parse", b).decode().strip(), t, cur, b))
        git("symbolic-ref", "HEAD", "refs/heads/" + b)
mode = seed % 3
if mode == 0:
    git("gc", "-q")
    git("update-ref", "refs/heads/after", heads[9])
elif mode == 1:
    git("repack", "-q", "-d")
    git("commit-tree", "-m", "x", "HEAD^{tree}")
    git("repack", "-q", "-d")
    git("multi-pack-index", "write")
else:
    pack = os.path.join(target, ".git/objects/pack")
    names = [n for n in os.listdir(pack) if n.endswith(".pack")]
    for n in names:
        os.rename(os.path.join(pack, n), os.path.join(target, ".git", n))
        os.chmod(os.path.join(target, ".git", n), 0o600)
    for n in os.listdir(pack):
        os.unlink(os.path.join(pack, n))
    for n in names:
        with open(os.path.join(target, ".git", n), "rb") as f:
            subprocess.run(["git", "-C", target, "unpack-objects", "-q"], stdin=f, env=env, check=True)
        os.unlink(os.path.join(target, ".git", n))
print(target, len(heads), "commits")
