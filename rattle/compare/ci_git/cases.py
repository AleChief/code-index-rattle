"""Случайные вызовы инструментов git для настоящих репозиториев."""
import json
import os
import subprocess

TOOLS = ["git_log", "git_show_file", "git_changed_files", "git_diff", "git_changes_by_object", "git_changed_functions"]
ENV = dict(os.environ, GIT_CONFIG_GLOBAL="/dev/null", GIT_CONFIG_NOSYSTEM="1")
DATES = ["2024-3-1", " 2024-01-01", "2024-01-0112:30", "2024-02-30", "2024-13-01", "1969-12-31", "0001-01-01", "9999-12-31",
         "9999-12-31 23:59", "1970-01-01", "2024-01-01 24:00", "2024-01-01T10:00:00", "+2024-01-01", "2024-01-01  09:05",
         "2024-01-01 9:5", "24-01-01", "2024/01/01", "2024-01-01 ", "вчера", "yesterday", "now", "2024-03-31 02:30",
         "2024-10-27 02:30", "2023-03-12 02:30", "2023-11-05 01:30", " -5-01-01", "2038-01-19 03:14", "2100-01-01"]
ZONES = ["+03:00", "UTC", "Z", "-05:30", "+3:0", "+14:59", "+15:00", "03:00", "+05", "", "Europe/Moscow", "-00:00", " utc ",
         "--3:00", "+-3:00", "+03:60", "-00:30"]
GLOBS = ["**/*.rs", "*.md", "src/**", "[", "{a,b}*", "**", "*.{c,h}", "docs/*", "**/Модуль*"]


def git(folder, *args):
    out = subprocess.run(["git", "-C", folder, "-c", "core.quotepath=false", *args], env=ENV, capture_output=True)
    return out.stdout.decode("utf-8", "replace")


class Facts:
    """Что есть в репозитории: из этого составляются осмысленные аргументы."""

    def __init__(self, alias, root, git_path=None):
        self.alias = alias
        at = git_path or root
        self.bare = git(at, "rev-parse", "--is-bare-repository").strip() == "true"
        self.at = at if self.bare else root
        self.commits = git(self.at, "log", "--format=%H").split()
        self.dates = git(self.at, "log", "--format=%cI").split()
        self.refs = [r.split("/", 2)[2] for r in git(self.at, "for-each-ref", "--format=%(refname)").split()]
        self.paths = {}

    def files(self, commit):
        if commit not in self.paths:
            here = [] if self.bare else ["."]
            names = git(self.at, "ls-tree", "-r", "--name-only", "-z", commit, *here).split("\0")
            self.paths[commit] = [p for p in names if p] or ["нет"]
        return self.paths[commit]

    def changed(self, old, new):
        here = [] if self.bare else ["--relative"]
        return [p for p in git(self.at, "diff", "--name-only", "-z", *here, old, new).split("\0") if p] or ["нет"]


class Cases:
    def __init__(self, facts, rnd, entry_points=False):
        self.facts, self.rnd, self.entry_points = facts, rnd, entry_points

    def date(self, f):
        rnd = self.rnd
        d = rnd.choice(f.dates) if f.dates else "2020-01-01T10:00:00Z"
        x = rnd.random()
        if x < .4:
            return d[:10]
        if x < .6:
            return d[:10] + " " + d[11:16]
        if x < .8:
            return d[:16]
        return rnd.choice(DATES)

    def rev(self, f):
        rnd = self.rnd
        x = rnd.random()
        if not f.commits:
            return rnd.choice(["HEAD", "main", "2020-01-01", "@"])
        if x < .45:
            return rnd.choice(f.commits)
        if x < .55:
            return rnd.choice(f.commits)[:rnd.choice([4, 6, 7, 10])]
        if x < .62:
            return rnd.choice(["HEAD~%d" % rnd.randrange(60), "HEAD^2", "HEAD^", "@", "HEAD~3^2~1", "HEAD@{1}", "HEAD:", ":/fix"])
        if x < .72 and f.refs:
            return rnd.choice(f.refs)
        if x < .95:
            return self.date(f)
        return rnd.choice(["", "  ", "-1", "--all", "нет", "HEAD..HEAD~1", "HEAD^{tree}", "a\u0000b", "HEAD ", "main:src", "0" * 40, "f" * 40, "deadbeef"])

    def path(self, f, commit):
        rnd = self.rnd
        p = rnd.choice(f.files(commit))
        x = rnd.random()
        if x < .72:
            return p
        if x < .84:
            return p.rsplit("/", 1)[0]
        return rnd.choice(["нет/такого", "", "/etc/passwd", "../x", "a/../b", "./" + p, p + "/", p.replace("/", "//"), "*.md", ":(glob)**/*.c",
                           ":!src", "src", ".", "a\u0000b", p[:-1] + "?", ":(icase)" + p.upper(), ":" + p, "**", p.split("/")[0]])

    def span(self, f, a):
        rnd = self.rnd
        if not f.commits:
            a["from"] = self.rev(f)
            return
        x = rnd.random()
        if x < .5:
            i = rnd.randrange(len(f.commits))
            j = min(len(f.commits) - 1, i + rnd.choice([1, 1, 2, 5, 20, 60]))
            a["to"], a["from"] = f.commits[i], f.commits[j]
            if rnd.random() < .15:
                a["to"], a["from"] = a["from"], a["to"]
        elif x < .9:
            a["from"] = self.rev(f)
            a["to"] = self.rev(f)
        elif x < .95:
            a["from"] = self.rev(f)
        else:
            a["to"] = self.rev(f)

    def make(self, tool):
        rnd = self.rnd
        f = rnd.choice(self.facts)
        a = {"repo": f.alias}
        commit = rnd.choice(f.commits) if f.commits else "HEAD"
        if tool == "git_log":
            if rnd.random() < .8:
                a["rev"] = self.rev(f)
            if rnd.random() < .5:
                a["path"] = self.path(f, commit)
            if rnd.random() < .7:
                a["limit"] = rnd.choice([1, 2, 5, 50, 500, 0])
        elif tool == "git_show_file":
            a["path"] = self.path(f, commit)
            if rnd.random() < .95:
                a["rev"] = commit if rnd.random() < .7 else self.rev(f)
            for k in ("line_start", "line_end"):
                if rnd.random() < .3:
                    a[k] = rnd.choice([0, 1, 2, 5, 30, 1000, 10**6])
            if rnd.random() < .3:
                a["max_chars"] = rnd.choice([0, 1, 10, 333, 5000, 10**7])
        elif tool == "git_changed_files":
            self.span(f, a)
            if rnd.random() < .3:
                a["path_glob"] = rnd.choice(GLOBS)
            if rnd.random() < .3:
                a["limit"] = rnd.choice([0, 1, 3, 10, 1000])
        elif tool == "git_changes_by_object":
            self.span(f, a)
            if rnd.random() < .5:
                a["include_files"] = rnd.random() < .8
            if rnd.random() < .3:
                a["limit"] = rnd.choice([0, 1, 3, 1000])
        elif tool == "git_diff":
            self.span(f, a)
            known = [x for x in (a.get("from"), a.get("to")) if x in f.commits]
            if len(known) == 2 and rnd.random() < .85:
                a["path"] = rnd.choice(f.changed(known[0], known[1]))
            else:
                a["path"] = self.path(f, known[0] if known else commit)
            if rnd.random() < .5:
                a["context_lines"] = rnd.choice([0, 1, 2, 5, 10, 100, 2**31 - 1, 2**32 + 2])
            if rnd.random() < .7:
                a["max_chars"] = rnd.choice([1, 100, 10**7, 10**7, 10**7, 0])
        elif tool == "git_changed_functions":
            self.span(f, a)
            if rnd.random() < .3:
                a["path_glob"] = rnd.choice(GLOBS)
            if rnd.random() < .7:
                a["limit"] = rnd.choice([0, 1] + [10000] * 12)
            if self.entry_points and rnd.random() < .6:
                a["include_entry_points"] = True
            if rnd.random() < .1:
                a[rnd.choice(["max_depth", "max_nodes"])] = rnd.choice([0, 1, 9999])
        if rnd.random() < .3:
            texts = tool in ("git_diff", "git_show_file")
            a["offset"] = rnd.choice([0, 1, 7, 40, 300, 10**6] if texts else [0, 1, 1, 2, 5, 1000])
        if tool == "git_changed_functions" and rnd.random() < .15:
            a["files_offset"] = rnd.choice([0, 1, 2, 5, 1000])
        if rnd.random() < .25:
            a["tz"] = rnd.choice(ZONES)
        if rnd.random() < .02:
            a[rnd.choice(list(a))] = rnd.choice([None, 5, -1, 1.5, "x", True, [], {}])
        if rnd.random() < .01:
            a.pop(rnd.choice(list(a)))
        return a


def without_page_call(text):
    """Готовый вызов следующей страницы и подсказку о смещении за концом дописывает сервер порта, а не
    инструмент: они убираются из обоих ответов. Сверяет их `rattle/compare/ci_mcp`."""
    try:
        answer = json.loads(text)
    except ValueError:
        return text
    page = answer.get("page") if isinstance(answer, dict) else None
    if not isinstance(page, dict):
        return text
    for name in ("pin", "next_call"):
        page.pop(name, None)
    if page.get("shown") == 0 and page.get("offset") and not page.get("has_more"):
        answer.pop("hint", None)
    return json.dumps(answer, ensure_ascii=False)
