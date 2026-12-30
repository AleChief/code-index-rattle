"""Разбор ревизий против `git rev-parse --verify`.

    python3 revisions.py PROBE РЕПОЗИТОРИЙ СЕМЯ ЧИСЛО

Известное отличие — сокращения `^!`, `^@` и `^-` в конце ревизии: порт их не разбирает,
а инструменты такую ревизию передать не могут, потому что дописывают `^{commit}`.
"""
import random
import subprocess
import sys

import cases

SELECTORS = ["0", "1", "2", "3", "7", "8", "9", "999", "-1", "-2", "-3", "-9", "u", "upstream", "UPSTREAM", "push", "yesterday",
             "2020-09-14", "2020-09-20 10:00", "1.month.ago", "now", "zzz", "", "1600000000", "3 days ago", "2020-10-01T00:00:00Z"]
PARENTS = ["~", "^", "~2", "^2", "^0", "~0", "~10", "^3", "~~", "^^", "~1^2~1", "~99999999999"]
PEELS = ["^{commit}", "^{commit}", "^{tree}", "^{tag}", "^{blob}", "^{}", "^{object}", "^{x}", "^{commit}~1", "^{/}", "^{/!-W}"]
NAMES = ["HEAD", "@", "HEAD", "FETCH_HEAD", "nope", "same", "abcd", "ann1", "nested", "tagtree"]


class Queries:
    def __init__(self, repo, rnd):
        self.repo, self.rnd = repo, rnd
        self.refs = self.git("for-each-ref", "--format=%(refname)").split()
        self.objects = [line.split()[0] for line in self.git("cat-file", "--batch-all-objects", "--batch-check").splitlines()]
        self.commits = self.git("rev-list", "--all", "--max-count=300").split()
        self.paths = self.git("ls-tree", "-r", "--name-only", "-z", "HEAD").split("\0")[:-1] or ["x"]
        self.subjects = [s for s in self.git("log", "--format=%s", "-n200").splitlines() if s] or ["x"]

    def git(self, *args):
        return cases.git(self.repo, *args)

    def ref(self):
        name = self.rnd.choice(self.refs)
        return self.rnd.choice([name, name.split("/", 1)[1], name.split("/", 2)[-1], name.split("/", 2)[-1]])

    def hash(self):
        rnd = self.rnd
        found = rnd.choice(self.objects if rnd.random() < .5 else self.commits)[:rnd.choice([40, 40, 12, 8, 7, 6, 5, 4, 4, 3])]
        return found.upper() if rnd.random() < .1 else found

    def base(self):
        rnd = self.rnd
        x = rnd.random()
        if x < .35:
            return self.ref()
        if x < .6:
            return self.hash()
        if x < .7:
            return rnd.choice(NAMES)
        if x < .85:
            return rnd.choice(["", "HEAD", "abcd", "main", "same", self.ref(), "refs/heads/abcd"]) + "@{" + rnd.choice(SELECTORS) + "}"
        if x < .9:
            return "v1.0-3-g" + rnd.choice(self.commits)[:rnd.choice([4, 7, 10])]
        if x < .95:
            return "@@{" + rnd.choice(SELECTORS) + "}"
        s = rnd.choice(self.subjects)
        return ":/" + rnd.choice([s[:8], "^" + s[:5].replace("(", "\\("), "!-" + s[:4], "[0-9]+$", "(a|b)c?", "", "!x", "*", "Пр.*ка 1", s[1:7]])

    def suffix(self):
        rnd = self.rnd
        x = rnd.random()
        if x < .35:
            return ""
        if x < .55:
            return rnd.choice(PARENTS)
        if x < .85:
            return rnd.choice(PEELS + ["^{/" + rnd.choice(self.subjects)[:4].replace("(", ".") + "}"])
        p = rnd.choice(self.paths)
        return ":" + rnd.choice([p, p.split("/")[0], p.split("/")[0] + "/", "./" + p, "", "nope", "/" + p, "../x", p + "/", "src/../" + p])

    def make(self):
        rnd = self.rnd
        q = self.base() + self.suffix() + (self.suffix() if rnd.random() < .3 else "")
        x = rnd.random()
        if x < .05:
            q = "^" + q
        elif x < .1:
            q += ".." + self.base()
        elif x < .12:
            q += "..." + self.base()
        elif x < .14:
            q += rnd.choice(["^!", "^@", "^-", "^-1"])
        return q + "^{commit}" if rnd.random() < .5 else q


def main():
    probe, repo, seed, count = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4])
    queries = Queries(repo, random.Random(seed))
    asked = [q for q in (queries.make() for _ in range(count)) if not q.startswith("-") and "\n" not in q]
    port = subprocess.run([probe, "rev", repo], input="\0".join(asked).encode(), env=cases.ENV, capture_output=True, check=True)
    answers = port.stdout.decode().split("\0")[:-1]
    assert len(answers) == len(asked), (len(answers), len(asked))
    bad = found = 0
    for query, got in zip(asked, answers):
        run = subprocess.run(["git", "-C", repo, "rev-parse", "--verify", "--quiet", query], env=cases.ENV, capture_output=True, text=True, errors="replace")
        want = run.stdout.strip() if run.returncode == 0 else "-"
        found += want != "-"
        if want != got:
            bad += 1
            if bad <= 15:
                print(repr(query), "git", want, "порт", got)
    print(repo.rstrip("/").split("/")[-1], "ревизий", len(asked), "найдено", found, "расхождений", bad)


main()
