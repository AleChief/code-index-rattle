#!/usr/bin/env python3
"""Сверка ci_copy с живым code-index-copy.

Каждый случай — маленький репозиторий. Обе программы получают его точную копию по одному
и тому же пути, по очереди. Сравниваются код выхода, отчёт, файлы копии, их время,
конфигурация, состояние git у исходника и копии и список файлов в индексе копии.

    copies.py ОРИГИНАЛ ПОРТ ИНДЕКСАТОР_ОРИГИНАЛА ИНДЕКСАТОР_ПОРТА РАБОЧАЯ_ПАПКА ЧТО...

ЧТО — имя случая, `fuzz:СЕМЯ:ЧИСЛО` (случайные репозитории), `real:РЕПОЗИТОРИЙ` (настоящий) или `damage:СЕМЯ:ЧИСЛО`
(испорченные файлы git, только порт). Без него — все случаи по одному.
"""
import hashlib
import json
import os
import random
import re
import shutil
import sqlite3
import struct
import subprocess
import sys

ORIGINAL, PORT, INDEXER, PORT_INDEXER, WORK = [os.path.abspath(p) for p in sys.argv[1:6]]
WANTED = sys.argv[6:]
RUN = WORK + "/run"
BASE = WORK + "/base"
OLD = 1_577_836_800
ENV = {
    k: v
    for k, v in os.environ.items()
    if not k.startswith("GIT_") and k not in ("EMAIL", "XDG_CONFIG_HOME")
}
ENV.update(HOME=WORK + "/home", GIT_CONFIG_NOSYSTEM="1", LC_ALL="C", TZ="Europe/Moscow")
# Дата коммитов исходника постоянна, иначе их имена в списке известных отличий менялись бы каждый раз.
DATED = dict(ENV, GIT_AUTHOR_DATE=f"@{OLD} +0300", GIT_COMMITTER_DATE=f"@{OLD} +0300")
CASES = {}


def sh(folder, *args, ok=True, env=None):
    done = subprocess.run(args, cwd=folder, env=env or ENV, capture_output=True)
    if ok and done.returncode:
        raise SystemExit(f"{args} в {folder}: {done.stderr.decode(errors='replace')}")
    return done.stdout.decode("utf-8", "surrogateescape")


def git(folder, *args, env=DATED, **more):
    return sh(folder, "git", *args, env=env, **more)


def put(folder, name, data=b"", mode=None):
    path = os.path.join(folder, name)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    if isinstance(data, str):
        data = data.encode()
    if os.path.lexists(path):
        os.remove(path)
    with open(path, "wb") as out:
        out.write(data)
    os.utime(path, (OLD, OLD))
    if mode:
        os.chmod(path, mode)


def commit(src, message="один"):
    git(src, "add", "-A")
    git(src, "commit", "-qm", message, "--allow-empty")


def index(src):
    """Индексы обоих видов: каждая программа берёт свой."""
    sh(src, INDEXER, "index", src)
    sh(src, PORT_INDEXER, "index", src)


def case(*args, cwd=None, env=None, dest="dst"):
    """Функция наполняет исходник; аргументы — после ИСХОДНИК ПРИЁМНИК."""

    def wrap(fill):
        CASES[fill.__name__] = (fill, list(args), cwd, env or {}, dest)
        return fill

    return wrap


TREE = ["--worktree", "--branch", "ветка/новая"]
HOME = ["--index-home", RUN + "/home", "--port", "8123", "--alias", "a.b-c+d_e"]


def usual(src):
    put(src, "a.py", "def a():\n    return b()\n")
    put(src, "d/b.py", "def b():\n    return 1\n")
    put(src, "d/e/c.bsl", "Процедура В()\n    Г();\nКонецПроцедуры\n")
    put(src, "run.sh", "#!/bin/sh\necho 1\n", 0o755)
    put(src, "имя с пробелом.md", "текст\n")
    os.symlink("a.py", src + "/link")
    os.symlink("нет такого", src + "/broken")
    commit(src)


@case()
def copy_plain(src):
    usual(src)
    index(src)


@case(*TREE)
def tree_plain(src):
    usual(src)
    index(src)


@case(*TREE, *HOME, "--language", "python")
def tree_with_home(src):
    usual(src)
    index(src)


@case(*HOME)
def copy_with_home(src):
    usual(src)


@case()
def copy_untracked_and_edited(src):
    usual(src)
    put(src, "untracked.py", "def quokka():\n    return 'secret'\n")
    put(src, "a.py", "def a():\n    return 'edited'\n")
    os.remove(src + "/d/b.py")
    index(src)
    put(src, ".code-index/config.json", '{"exclude": []}\n')


@case(*TREE)
def tree_untracked_and_edited(src):
    usual(src)
    put(src, "untracked.py", "def quokka():\n    return 'secret'\n")
    put(src, "a.py", "def a():\n    return x()\n")
    os.remove(src + "/d/b.py")
    index(src)
    put(src, ".code-index/config.json", '{"exclude": []}\n', 0o444)


@case(*TREE, "--commit", "HEAD~1")
def tree_of_old_commit(src):
    usual(src)
    put(src, "a.py", "def a():\n    return 'new'\n")
    put(src, "new.py", "def new():\n    pass\n")
    git(src, "rm", "-q", "d/b.py")
    commit(src, "два")
    index(src)


@case(*TREE, "--commit", "боковая")
def tree_of_side_branch(src):
    usual(src)
    git(src, "checkout", "-qb", "боковая")
    put(src, "side.py", "side = 1\n")
    commit(src, "сбоку")
    git(src, "checkout", "-q", "-")


@case(*TREE)
def tree_with_staged_changes(src):
    usual(src)
    put(src, "a.py", "def a():\n    return 'staged'\n")
    put(src, "added.py", "added = 1\n")
    git(src, "add", "a.py", "added.py")
    git(src, "rm", "-q", "--cached", "run.sh")
    os.chmod(src + "/d/b.py", 0o755)
    index(src)


@case(*TREE)
def tree_type_changes(src):
    usual(src)
    os.remove(src + "/link")
    put(src, "link", "a.py")
    os.remove(src + "/run.sh")
    os.symlink("a.py", src + "/run.sh")
    shutil.rmtree(src + "/d/e")
    put(src, "d/e", "был каталог")
    index(src)


@case(*TREE)
def tree_behind_symlink(src):
    usual(src)
    os.rename(src + "/d", src + "/real")
    os.symlink("real", src + "/d")
    index(src)


@case()
def copy_with_merge_conflict(src):
    conflict(src)


@case(*TREE)
def tree_with_merge_conflict(src):
    conflict(src)


def conflict(src):
    usual(src)
    git(src, "checkout", "-qb", "other")
    put(src, "a.py", "def a():\n    return 'other'\n")
    commit(src, "там")
    git(src, "checkout", "-q", "-")
    put(src, "a.py", "def a():\n    return 'mine'\n")
    commit(src, "тут")
    git(src, "merge", "other", ok=False)


@case(*TREE)
def tree_marks(src):
    usual(src)
    git(src, "update-index", "--assume-unchanged", "a.py")
    git(src, "update-index", "--skip-worktree", "d/b.py")
    put(src, "a.py", "def a():\n    return 'hidden'\n")
    put(src, "d/b.py", "def b():\n    return 'hidden'\n")


@case()
def copy_modes(src):
    put(src, "ro.txt", "только чтение\n", 0o444)
    put(src, "x.sh", "x\n", 0o711)
    commit(src)
    os.chmod(src + "/x.sh", 0o600)
    index(src)


@case(*TREE)
def tree_readonly_and_empty(src):
    put(src, "ro.txt", "только чтение\n", 0o444)
    put(src, "empty", "")
    put(src, "big.bin", bytes(range(256)) * 3000)
    commit(src)


@case(*TREE)
def tree_submodule(src):
    usual(src)
    other = os.path.dirname(src) + "/other"
    os.makedirs(other)
    git(other, "init", "-q")
    put(other, "inner.txt", "внутри\n")
    commit(other)
    git(src, "-c", "protocol.file.allow=always", "submodule", "add", "-q", other, "libs/other")
    commit(src, "подмодуль")
    index(src)


@case(*TREE)
def tree_packed(src):
    usual(src)
    for number in range(12):
        put(src, f"d/{number}.txt", "строка\n" * (50 + number))
        commit(src, f"n{number}")
    git(src, "tag", "-a", "v1", "-m", "тег")
    git(src, "gc", "-q")
    git(src, "pack-refs", "--all")


@case(*TREE, "--commit", "v1")
def tree_of_tag(src):
    usual(src)
    git(src, "tag", "-a", "v1", "-m", "тег")
    put(src, "late.py", "late = 1\n")
    commit(src, "после")


@case(*TREE)
def tree_from_linked_worktree(src):
    usual(src)
    main = os.path.dirname(src) + "/main"
    os.rename(src, main)
    git(main, "worktree", "add", "-q", "-b", "linked", src)
    put(src, "a.py", "def a():\n    return 'linked'\n")


@case(*TREE)
def tree_detached(src):
    usual(src)
    git(src, "checkout", "-q", "--detach")


@case(*TREE)
def tree_no_logs(src):
    usual(src)
    git(src, "config", "core.logAllRefUpdates", "false")


@case(*TREE)
def tree_logs_always(src):
    usual(src)
    git(src, "config", "core.logAllRefUpdates", "always")


@case(*TREE)
def tree_shared(src):
    usual(src)
    git(src, "config", "core.sharedRepository", "group")


@case(*TREE)
def tree_shared_exact(src):
    usual(src)
    git(src, "config", "core.sharedRepository", "0640")


@case(*TREE)
def tree_no_links_no_modes(src):
    usual(src)
    git(src, "config", "core.symlinks", "false")
    git(src, "config", "core.fileMode", "false")
    os.chmod(src + "/a.py", 0o755)
    os.remove(src + "/link")
    put(src, "link", "a.py")


@case(*TREE)
def tree_hook(src):
    usual(src)
    put(src, ".git/hooks/post-checkout", "#!/bin/sh\ntouch hook-marker\n", 0o755)
    put(src, ".git/hooks/reference-transaction", "#!/bin/sh\ntouch hook-marker\n", 0o755)


@case(*TREE)
def tree_sparse_cone(src):
    many(src)
    git(src, "sparse-checkout", "set", "--cone", "p/q", "r")
    index(src)


@case(*TREE)
def tree_sparse_index(src):
    many(src)
    git(src, "sparse-checkout", "set", "--cone", "--sparse-index", "p/q")


@case()
def copy_sparse_index(src):
    many(src)
    git(src, "sparse-checkout", "set", "--cone", "--sparse-index", "p/q")
    index(src)


@case(*TREE)
def tree_sparse_patterns(src):
    many(src)
    git(src, "sparse-checkout", "set", "--no-cone", "/*", "!/p/", "/p/q/*.txt", "!2.txt", "s/")
    index(src)


def many(src):
    for folder in ("", "p/", "p/q/", "p/q/deep/", "p/z/", "r/", "r/x/", "s/", "s/t/"):
        for number in range(3):
            put(src, f"{folder}{number}.txt", f"{folder}{number}\n")
    commit(src)


@case(*TREE)
def tree_split_index(src):
    many(src)
    git(src, "config", "splitIndex.maxPercentChange", "100")
    git(src, "update-index", "--split-index")
    put(src, "p/0.txt", "другое\n")
    git(src, "add", "p/0.txt")
    git(src, "rm", "-q", "--cached", "r/1.txt")


@case()
def copy_split_index(src):
    tree_split_index(src)


@case(*TREE)
def tree_index_v4(src):
    many(src)
    git(src, "update-index", "--index-version", "4")


@case(*TREE)
def tree_replaced_blob(src):
    usual(src)
    old = git(src, "rev-parse", "HEAD:a.py").strip()
    put(src, "tmp", "def replaced():\n    pass\n")
    new = git(src, "hash-object", "-w", "tmp").strip()
    os.remove(src + "/tmp")
    git(src, "replace", old, new)


@case(*TREE)
def tree_ident(src):
    put(src, ".gitattributes", "*.c ident\n")
    put(src, "a.c", "/* $Id$ */\nx\n$Id: чужое тут $\n$Id: сжать$ $Id:$ $Id$$Id$\n$Id: без конца\n")
    put(src, "b.txt", "$Id$\n")
    commit(src)


@case(*TREE)
def ident_git_loses_data(src):
    """Известное отличие: git выбрасывает `$Idx` перед `$Id: a$`."""
    put(src, ".gitattributes", "*.c ident\n")
    put(src, "a.c", "$Id$\n")
    commit(src)
    put(src, "a.c", "x $Idx$Id: a$\n")
    empty = git(src, "hash-object", "-w", "-t", "tree", "/dev/null").strip()
    git(src, "--attr-source=" + empty, "add", "a.c")
    git(src, "commit", "-qm", "два")


@case(*TREE)
def tree_encodings(src):
    names = ("UTF-16", "UTF-16LE", "UTF-16BE", "UTF-16LE-BOM", "utf-16be-bom", "UTF-32", "cp1251", "koi8-r")
    rules = ""
    for number, name in enumerate(names):
        rules += f"f{number}.txt text working-tree-encoding={name}\n"
    # Не всякую кодировку git читает, но пишет он во всех.
    for number in range(len(names)):
        put(src, f"f{number}.txt", "Привет, мир\nвторая строка\n")
    git(src, "add", "f*.txt")
    put(src, ".gitattributes", rules)
    git(src, "add", ".gitattributes")
    git(src, "commit", "-qm", "один")
    sh(src, "sh", "-c", "rm f*.txt; git checkout -- .")
    put(src, "f6.txt", "Правка\n".encode("cp1251"))
    put(src, "f0.txt", "Привет, мир\nвторая строка\n".encode("utf-16"))
    put(src, "f2.txt", "Привет, мир\nвторая строка\n")


@case(*TREE)
def tree_unencodable(src):
    put(src, "f.txt", "日本語\n")
    commit(src)
    put(src, ".gitattributes", "f.txt working-tree-encoding=cp1251\n")
    git(src, "add", ".gitattributes")
    git(src, "commit", "-qm", "кодировка")


@case(*TREE)
def tree_filter_without_driver(src):
    put(src, ".gitattributes", "*.bin filter=lfs diff=lfs merge=lfs -text\n")
    put(src, "a.bin", "version https://git-lfs.github.com/spec/v1\noid sha256:" + "a" * 64 + "\nsize 5\n")
    commit(src)


@case(*TREE)
def tree_filter_clean_source(src):
    git(src, "config", "filter.rot.clean", "tr a-z n-za-m")
    git(src, "config", "filter.rot.smudge", "tr n-za-m a-z")
    put(src, ".gitattributes", "*.rot filter=rot\n")
    put(src, "a.rot", "hello\n")
    put(src, "b.txt", "hello\n")
    commit(src)
    os.utime(src + "/a.rot", (OLD + 5, OLD + 5))


def with_lfs(src, option=""):
    git(src, "config", "filter.lfs.clean", "git-lfs clean -- %f")
    git(src, "config", "filter.lfs.smudge", f"git-lfs smudge {option}-- %f")
    git(src, "config", "filter.lfs.process", f"git-lfs filter-process {option}".strip())
    git(src, "config", "filter.lfs.required", "true")
    put(src, ".gitattributes", "*.bin filter=lfs diff=lfs merge=lfs -text\n")
    put(src, "a.bin", bytes(range(256)) * 40)
    put(src, "d/b.bin", "другой файл\n")
    put(src, "empty.bin", "")
    commit(src)


@case(*TREE)
def tree_lfs(src):
    """Нужен установленный git-lfs."""
    with_lfs(src)
    index(src)


@case(*TREE)
def tree_lfs_edited(src):
    with_lfs(src)
    put(src, "a.bin", "правка")


@case(*TREE)
def tree_lfs_skipped(src):
    with_lfs(src, "--skip ")


@case(*TREE)
def tree_eol_raw(src):
    git(src, "config", "core.autocrlf", "true")
    put(src, "a.txt", "раз\nдва\n")
    commit(src)
    put(src, "a.txt", "раз\nдва\n")


@case(*TREE)
def tree_eol_crlf(src):
    git(src, "config", "core.autocrlf", "true")
    put(src, "a.txt", "раз\r\nдва\r\n")
    put(src, "b.txt", "раз\nдва\n")
    put(src, "c.txt", "раз\r\nдва\n")
    put(src, "bin", b"a\nb\0")
    commit(src)
    index(src)


@case(*TREE)
def tree_eol_name_quirk(src):
    git(src, "config", "core.autocrlf", "true")
    put(src, "a.txt", "раз\nдва\n")
    put(src, "new/w/crlf/x.txt", "раз\nдва\n")
    commit(src)


@case(*TREE)
def tree_replaces_stale_registration(src):
    usual(src)
    dest = os.path.dirname(src) + "/dst"
    git(src, "worktree", "add", "-q", "--detach", dest)
    shutil.rmtree(dest)


@case(*TREE)
def tree_same_folder_name(src):
    usual(src)
    git(src, "worktree", "add", "-q", "--detach", os.path.dirname(src) + "/x/dst")
    git(src, "worktree", "add", "-q", "--detach", os.path.dirname(src) + "/y/dst")


@case(*TREE, dest="deep/er/.a b~c..d.lock")
def tree_odd_folder_name(src):
    usual(src)


@case(*TREE)
def broken_index_of_worktree(src):
    broken_index(src)


@case(*TREE, "--commit", "боковая")
def broken_index_of_side_branch(src):
    broken_index(src)
    git(src, "checkout", "-qb", "боковая")
    put(src, "side.py", "side = 1\n")
    git(src, "add", "side.py")
    git(src, "commit", "-qm", "сбоку")
    git(src, "checkout", "-q", "-")


@case(*HOME)
def broken_index_of_copy(src):
    broken_index(src)
    os.makedirs(os.path.dirname(src) + "/dst")
    os.makedirs(os.path.dirname(src) + "/home")


def broken_index(src):
    usual(src)
    put(src, ".code-index/index.db", "это не база")
    put(src, ".code-index/index.rattle", "это не индекс")


@case(*TREE, *HOME)
def dest_occupied(src):
    usual(src)
    put(src, "../dst/keep.txt", "keep")


@case(*TREE, *HOME)
def dest_is_file(src):
    usual(src)
    put(src, "../dst", "keep")


@case(*TREE, *HOME)
def home_occupied(src):
    usual(src)
    put(src, "../home/keep.txt", "keep")


@case(*TREE)
def dest_empty(src):
    usual(src)
    os.makedirs(os.path.dirname(src) + "/dst")


@case("--index-home", RUN + "/dst/home", "--port", "1", "--alias", "a")
def home_inside_dest(src):
    usual(src)


@case("--worktree", "--branch", "main/x")
def branch_under_branch(src):
    usual(src)


@case("--worktree", "--branch", "over")
def branch_over_branch(src):
    usual(src)
    git(src, "branch", "over/one")


@case("--worktree", "--branch", "main")
def branch_exists(src):
    usual(src)


@case("--worktree", "--branch", "плохое имя")
def branch_name_invalid(src):
    usual(src)


@case("--worktree", "--branch", "b", "--commit", "HEAD:a.py")
def commit_is_blob(src):
    usual(src)


@case("--worktree", "--branch", "b", "--commit", "нет")
def commit_unknown(src):
    usual(src)


@case("--worktree", "--branch", "b", "--commit", "^HEAD")
def commit_negated(src):
    usual(src)


@case("--worktree", "--branch", "b")
def no_commits(src):
    put(src, "a", "a")


@case()
def no_commits_copy(src):
    put(src, "a", "a")
    git(src, "add", "a")


@case()
def not_a_repository(src):
    shutil.rmtree(src + "/.git")


@case()
def bad_autocrlf(src):
    usual(src)
    git(src, "config", "core.autocrlf", "bogus")


@case(*TREE, env={"GIT_DIR": "/nonexistent", "GIT_WORK_TREE": "/", "GIT_INDEX_FILE": "/x"})
def foreign_environment(src):
    usual(src)


@case(*TREE, env={"GIT_COMMITTER_NAME": " Кто <то>, ", "GIT_COMMITTER_EMAIL": "a b@c", "TZ": "Asia/Kolkata"})
def committer_from_environment(src):
    usual(src)


@case(*TREE, env={"HOME": "/nonexistent"})
def committer_unknown(src):
    usual(src)


@case(*TREE, env={"HOME": "/nonexistent", "EMAIL": "e@mail.invalid", "TZ": "America/St_Johns"})
def committer_from_email(src):
    usual(src)


@case(*TREE)
def committer_from_repository(src):
    usual(src)
    git(src, "config", "committer.name", "Отдельный")
    git(src, "config", "user.useConfigOnly", "true")


@case(*TREE, env={"HOME": "/nonexistent"})
def committer_only_from_config(src):
    usual(src)
    git(src, "config", "user.useConfigOnly", "true")


@case(*TREE, env={"GIT_COMMITTER_NAME": ""})
def committer_empty_name(src):
    usual(src)


@case(*TREE, env={"GIT_COMMITTER_EMAIL": ""})
def committer_empty_email(src):
    usual(src)


@case(*TREE, env={"EMAIL": "e@mail.invalid"})
def committer_empty_settings(src):
    usual(src)
    for key in ("user.name", "user.email", "committer.name", "committer.email"):
        git(src, "config", key, "")


@case(*TREE, cwd="src", dest="../dst")
def relative_paths(src):
    usual(src)
    index(src)


@case(*TREE)
def tree_1c(src):
    put(src, "Configuration.xml", CONFIGURATION)
    put(src, "ConfigDumpInfo.xml", "<ConfigDumpInfo/>\n")
    for name in ("Общий", "Лишний", "Правленый"):
        put(src, f"CommonModules/{name}/Ext/Module.bsl", MODULE.replace("ИМЯ", name))
        put(src, f"CommonModules/{name}.xml", COMMON.replace("ИМЯ", name))
    put(src, ".gitignore", "*Лишний*\n")
    commit(src)
    put(src, "CommonModules/Правленый/Ext/Module.bsl", MODULE.replace("ИМЯ", "Другой"))
    index(src)


CONFIGURATION = """<?xml version="1.0" encoding="UTF-8"?>
<MetaDataObject xmlns="http://v8.1c.ru/8.3/MDClasses" version="2.9">
<Configuration uuid="1"><Properties><Name>Проба</Name></Properties><ChildObjects>
<CommonModule>Общий</CommonModule><CommonModule>Лишний</CommonModule><CommonModule>Правленый</CommonModule>
</ChildObjects></Configuration></MetaDataObject>
"""
COMMON = """<?xml version="1.0" encoding="UTF-8"?>
<MetaDataObject xmlns="http://v8.1c.ru/8.3/MDClasses" version="2.9">
<CommonModule uuid="2"><Properties><Name>ИМЯ</Name><Server>true</Server></Properties></CommonModule></MetaDataObject>
"""
MODULE = "Процедура ИМЯ() Экспорт\n    Общий.Общий();\nКонецПроцедуры\n"


# --- состояние после запуска ---


def tree_state(folder, src=None, skip=()):
    out = {}
    if not os.path.isdir(folder):
        return {"": "нет"} if not os.path.lexists(folder) else {"": "не папка"}
    out["."] = oct(os.lstat(folder).st_mode)
    for root, dirs, files in os.walk(folder):
        dirs.sort()
        rel = os.path.relpath(root, folder)
        rel = "" if rel == "." else rel + "/"
        dirs[:] = [d for d in dirs if rel + d not in skip]
        for name in dirs + files:
            path = os.path.join(root, name)
            if rel + name in skip:
                continue
            stat = os.lstat(path)
            if os.path.islink(path):
                out[rel + name] = ["ссылка", os.readlink(path)]
            elif os.path.isdir(path):
                out[rel + name] = ["папка", oct(stat.st_mode)]
            else:
                with open(path, "rb") as data:
                    digest = hashlib.sha256(data.read()).hexdigest()
                row = ["файл", oct(stat.st_mode), digest]
                if src:
                    try:
                        row.append(os.stat(os.path.join(src, rel + name)).st_mtime_ns == stat.st_mtime_ns)
                    except OSError:
                        row.append("нет в исходнике")
                out[rel + name] = row
    return out


def index_state(path):
    """Файл index без чисел о файлах: они у каждого запуска свои."""
    if not os.path.isfile(path):
        return None
    raw = open(path, "rb").read()
    if hashlib.sha1(raw[:-20]).digest() != raw[-20:]:
        return "контрольная сумма не сошлась"
    version, count = struct.unpack(">II", raw[4:12])
    out, at = [version], 12
    for _ in range(count):
        start = at
        stat = struct.unpack(">10I", raw[at : at + 40])
        flags = struct.unpack(">H", raw[at + 60 : at + 62])[0]
        at += 62
        more = None
        if flags & 0x4000:
            more = raw[at : at + 2].hex()
            at += 2
        end = raw.index(b"\0", at)
        name = raw[at:end].decode()
        at = start + ((end - start) // 8 + 1) * 8 if version < 4 else end + 1
        out.append([name, oct(stat[6]), stat[9], any(stat[:4]), raw[start + 40 : start + 60].hex(), flags, more])
    while at < len(raw) - 20:
        size = struct.unpack(">I", raw[at + 4 : at + 8])[0]
        out.append([raw[at : at + 4].decode(), raw[at + 8 : at + 8 + size].hex()])
        at += 8 + size
    return out


def without_times(text):
    return re.sub(r"> \d+ ([+-]\d{4})", r"> ВРЕМЯ \1", text)


def git_state(src, dest):
    out = {}
    if not os.path.exists(src + "/.git"):
        return out
    common = git(src, "rev-parse", "--path-format=absolute", "--git-common-dir", ok=False).strip()
    if not common:
        return out
    files = {}
    for root, dirs, names in os.walk(common):
        rel = os.path.relpath(root, common)
        # В lfs пишет сам git-lfs, когда его запускают `git diff` и сверка.
        if rel.split("/")[0] in ("objects", "hooks", "lfs"):
            dirs[:] = []
            continue
        for name in dirs + names:
            path = os.path.join(root, name)
            key = os.path.normpath(os.path.join(rel, name))
            mode = oct(os.lstat(path).st_mode)
            if os.path.isdir(path):
                files[key] = mode
            elif name == "index":
                # Свой index исходника git при сверке перечитывает и переписывает.
                files[key] = [mode, index_state(path) if "worktrees/" in key else None]
            else:
                files[key] = [mode, without_times(open(path, "rb").read().decode("utf-8", "replace"))]
    out["files"] = files
    out["refs"] = git(src, "for-each-ref")
    out["worktrees"] = git(src, "worktree", "list", "--porcelain")
    out["fsck"] = git(src, "fsck", "--connectivity-only", ok=False)
    if os.path.exists(dest + "/.git"):
        out["status"] = git(dest, "status", "--porcelain=v2", "--branch", "--ignored", ok=False)
        out["status"] = re.sub(r".*\.code-index.*\n", "", out["status"])
        out["ls"] = git(dest, "ls-files", "-s", "-v", ok=False)
        out["diff"] = git(dest, "diff", "HEAD", ok=False)
    return out


def indexed(dest, is_port):
    """Список файлов в индексе копии."""
    if is_port:
        path = dest + "/.code-index/index.rattle.files"
        if not os.path.isfile(path):
            return None
        raw = open(path, "rb").read()
        version, count = struct.unpack("<II", raw[8:16])
        # Перед путём стоят признак и mtime, с версии 2 ещё и сумма записи.
        fixed = 9 if version == 1 else 17
        starts = struct.unpack(f"<{count + 1}Q", raw[16 : 16 + 8 * (count + 1)])
        return [raw[a + fixed : b].decode() for a, b in zip(starts, starts[1:])]
    path = dest + "/.code-index/index.db"
    if not os.path.isfile(path):
        return None
    base = sqlite3.connect(path)
    rows = [row[0] for row in base.execute("SELECT path FROM files")]
    base.close()
    return sorted(rows, key=lambda p: p.encode())


def unusual(text):
    """Имя программы в подсказках у порта своё."""
    return text.replace("code-index-copy", "ПРОГРАММА").replace("ci_copy", "ПРОГРАММА")


def run(program, fill_args, spent):
    _, args, cwd, env, dest = fill_args
    src = RUN + "/src"
    shutil.rmtree(RUN, ignore_errors=True)
    sh(WORK, "cp", "-a", BASE, RUN)
    if os.path.exists(src + "/.git"):
        git(src, "update-index", "-q", "--refresh", ok=False)
    full = dict(ENV, **env)
    place = [".", dest] if cwd else [src, RUN + "/" + dest]
    done = subprocess.run([program, *place, *args], cwd=RUN + "/" + (cwd or "."), env=full, capture_output=True)
    report = json.loads(unusual(done.stdout.decode()))
    timings = report.pop("timings_ms")
    if timings["total"] > 1000:
        spent.append(f"{timings['total']} мс")
    timings = list(timings)
    report.pop("fts_optimized")
    dest = os.path.normpath(os.path.join(RUN, cwd or ".", dest))
    is_port = program == PORT
    own = (".git", ".code-index/index.db", ".code-index/index.db-wal", ".code-index/index.db-shm")
    own += (".code-index/index.rattle", ".code-index/index.rattle.files", ".code-index/bsl.rattle")
    own += (".code-index/bsl.rattle.changes",)
    home = {}
    if os.path.isdir(RUN + "/home"):
        for name in sorted(os.listdir(RUN + "/home")):
            home[name] = open(RUN + "/home/" + name).read()
    state = {
        "код": done.returncode,
        "отчёт": report,
        "порядок полей": [list(report), timings],
        "ход": unusual(done.stderr.decode()),
        "копия": tree_state(dest, src, own),
        "исходник": tree_state(src, None, own),
        "git": git_state(src, dest),
        "конфигурация": home,
        "папка": sorted(os.listdir(RUN)),
        "файлы индекса": indexed(dest, is_port),
    }
    leftovers = [n for n in os.listdir(dest + "/.code-index")] if os.path.isdir(dest + "/.code-index") else []
    return state, leftovers


def differences(left, right, path=""):
    if isinstance(left, dict) and isinstance(right, dict):
        for key in sorted(set(left) | set(right)):
            yield from differences(left.get(key, "—"), right.get(key, "—"), f"{path}/{key}")
    elif isinstance(left, list) and isinstance(right, list) and len(left) == len(right):
        for number, (a, b) in enumerate(zip(left, right)):
            yield from differences(a, b, f"{path}/{number}")
    elif left != right:
        yield path, left, right


def check(name, fill_args):
    shutil.rmtree(BASE, ignore_errors=True)
    src = BASE + "/src"
    os.makedirs(src)
    git(src, "init", "-q", "-b", "main")
    # Исходник строится по пути запуска: пути записаны и в индексах, и в подмодулях.
    shutil.rmtree(RUN, ignore_errors=True)
    os.rename(BASE, RUN)
    fill_args[0](RUN + "/src")
    os.rename(RUN, BASE)
    spent = []
    left, _ = run(ORIGINAL, fill_args, spent)
    right, leftovers = run(PORT, fill_args, spent)
    found = list(differences(left, right))
    if any(n.startswith("index.db") for n in leftovers):
        found.append(("/лишнее в копии", "", leftovers))
    print(f"{'=' if not found else '!'} {name}: {left['код']} {left['отчёт']['ok']}", *spent)
    for path, a, b in found:
        a, b = (str(value).replace(WORK, "$WORK") for value in (a, b))
        print(f"    {path}\n      оригинал: {a!r}\n      порт:     {b!r}")
    return len(found)


# --- случайные репозитории: атрибуты, концы строк, правки ---


def random_text(rnd):
    kind = rnd.random()
    if kind < 0.1:
        return bytes(rnd.randrange(256) for _ in range(rnd.randrange(300)))
    ends = rnd.choice([["\n"], ["\n"], ["\r\n"], ["\n", "\r\n"], ["\n", "\r"], ["\r"], [""]])
    words = ["слово", "word", "$Id$", "$Id: abc $", "$Id: a b c $", "$", "$I", "$Id", "$Id:x y$", "$Id: a\0b c$", "$Id: a\tb$", "\t", "\x1b", "\x01", "\x7f", "текст " * 9]
    out = "".join(rnd.choice(words) + rnd.choice(ends) for _ in range(rnd.randrange(12)))
    if rnd.random() < 0.1:
        out += "\x1a"
    if rnd.random() < 0.05:
        out += "\0"
    # Здесь git теряет данные, а порт нет: случай ident_git_loses_data.
    return re.sub(r"(\$Id(\r\n|[^:$]))(?=\$Id:)", r"\1 ", out).encode()


def random_case(seed):
    rnd = random.Random(seed)
    names = ["a.txt", "b.c", "c.py", "d/a.txt", "d/e/b.c", "d/e/x.py", "w/crlf.txt", "ж.txt", "z"]
    marks = ["text", "-text", "text=auto", "text=input", "!text", "crlf", "-crlf", "crlf=input", "eol=lf", "eol=crlf"]
    marks += ["ident", "-ident", "binary", "text=странно", "eol", "working-tree-encoding=UTF-16LE", "my", "filter=half"]
    patterns = ["*", "*.txt", "*.c", "/a.txt", "d/**", "d/e/*.c", "e/", "[ab].*", "ж.txt", '"z"', "**/x.py"]

    def attributes():
        out = "[attr]my text eol=crlf ident\n" if rnd.random() < 0.3 else ""
        for _ in range(rnd.randrange(1, 5)):
            out += rnd.choice(patterns) + " " + " ".join(rnd.sample(marks, rnd.randrange(1, 4))) + "\n"
        return out

    def fill(src):
        for key, values in (
            ("core.autocrlf", ["true", "false", "input", "TRUE", "0", "1", None, None]),
            ("core.eol", ["lf", "crlf", "native", None, None, None]),
            ("core.safecrlf", ["false"]),
            ("filter.half.clean", ["cat", None]),
        ):
            value = rnd.choice(values)
            if value:
                git(src, "config", key, value)
        for round_ in range(2):
            for name in names:
                if rnd.random() < 0.6:
                    put(src, name, random_text(rnd), rnd.choice([0o644, 0o644, 0o755]))
            if rnd.random() < 0.7:
                put(src, ".gitattributes", attributes())
            if rnd.random() < 0.3:
                put(src, "d/.gitattributes", attributes())
            # С атрибутом кодировки git сохраняет не всякое содержимое.
            empty = git(src, "hash-object", "-w", "-t", "tree", "/dev/null").strip()
            if rnd.random() < 0.5 or subprocess.run(["git", "add", "-A"], cwd=src, env=ENV, capture_output=True).returncode:
                git(src, "--attr-source=" + empty, "add", "-A")
            git(src, "commit", "-qm", str(round_), "--allow-empty")
        if rnd.random() < 0.2:
            put(src, ".git/info/attributes", attributes())
        for name in names:
            path = os.path.join(src, name)
            step = rnd.random()
            if step < 0.15:
                put(src, name, random_text(rnd))
            elif step < 0.25 and os.path.exists(path):
                data = open(path, "rb").read()
                put(src, name, data.replace(b"\r\n", b"\n"))
            elif step < 0.35 and os.path.exists(path):
                data = open(path, "rb").read()
                put(src, name, data.replace(b"\r\n", b"\n").replace(b"\n", b"\r\n"))
            elif step < 0.4 and os.path.exists(path):
                os.remove(path)
            elif step < 0.5 and os.path.exists(path):
                os.utime(path, (OLD + 9, OLD + 9))
            elif step < 0.55 and os.path.exists(path):
                git(src, "rm", "-q", "--cached", name, ok=False)
        if rnd.random() < 0.2:
            put(src, ".gitattributes", attributes())
        if rnd.random() < 0.3:
            index(src)

    args = ["--worktree", "--branch", "b"]
    if rnd.random() < 0.3:
        args += ["--commit", "HEAD~1"]
    if rnd.random() < 0.1:
        args = []
    return (fill, args, None, {}, "dst")


def damaged(seed):
    """Порт на испорченном репозитории: не падает, а после отказа копии нет и исходник цел."""
    rnd = random.Random(seed)
    shutil.rmtree(RUN, ignore_errors=True)
    src = RUN + "/src"
    os.makedirs(src)
    git(src, "init", "-q", "-b", "main")
    rnd.choice([usual, many, tree_encodings, tree_sparse_patterns, tree_split_index, tree_same_folder_name])(src)
    if rnd.random() < 0.5:
        git(src, "gc", "-q")
        git(src, "pack-refs", "--all")
    sh(src, PORT_INDEXER, "index", src)
    names = []
    for root, _, files in os.walk(src + "/.git"):
        names += [os.path.join(root, n) for n in files if "/hooks" not in root and not n.endswith(".sample")]
    names += [src + "/.code-index/" + n for n in os.listdir(src + "/.code-index")] + [src + "/.gitattributes"]
    small = [n for n in names if "/objects/" not in n]
    for name in rnd.sample(small if rnd.random() < 0.6 else names, 1 + (rnd.random() < 0.3)):
        data = bytearray(open(name, "rb").read()) if os.path.exists(name) else bytearray()
        step = rnd.random()
        if step < 0.5 and data:
            for _ in range(rnd.choice([1, 1, 3, 20])):
                data[rnd.randrange(len(data))] = rnd.randrange(256)
        elif step < 0.7:
            del data[rnd.randrange(len(data) + 1) :]
        elif step < 0.85:
            at = rnd.randrange(len(data) + 1)
            data[at:at] = bytes(rnd.randrange(256) for _ in range(rnd.randrange(1, 40)))
        else:
            data = bytearray(rnd.choice([b"", b"\0" * 50, b"/" * 5000, b"[core]\n\tbare = true\n", b"ref: refs/heads/main"]))
        if os.path.exists(name):
            os.remove(name)
        with open(name, "wb") as out:
            out.write(data)
    before = tree_state(src, None, (".git",))
    args = [PORT, src, RUN + "/dst"] + (TREE if rnd.random() < 0.8 else [])
    try:
        done = subprocess.run(args, env=ENV, capture_output=True, timeout=30)
    except subprocess.TimeoutExpired:
        return "зависание"
    try:
        report = json.loads(done.stdout.decode())
    except ValueError:
        return f"код {done.returncode}, отчёта нет: {done.stderr.decode(errors='replace')[-300:]}"
    if report["ok"] != (done.returncode == 0) or done.returncode not in (0, 2, 3, 4, 5, 6):
        return f"код {done.returncode}: {report}"
    if not report["ok"] and os.path.exists(RUN + "/dst"):
        return f"после отказа осталась копия: {report}"
    if tree_state(src, None, (".git",)) != before:
        return "исходник изменён"
    KINDS[done.returncode] = KINDS.get(done.returncode, 0) + 1
    return None


KINDS = {}


def real_case(path):
    """Настоящий репозиторий: объекты берутся из него самого, в него ничего не пишется."""

    def fill(src):
        shutil.rmtree(src)
        git(os.path.dirname(src), "clone", "-q", "--shared", path, src)
        names = git(src, "ls-files", "-z").split("\0")[:-1]
        for name in names[:: max(1, len(names) // 9)]:
            if os.path.isfile(src + "/" + name) and not os.path.islink(src + "/" + name):
                with open(src + "/" + name, "a") as out:
                    out.write("правка\n")
        put(src, "untracked.py", "def quokka():\n    return 'secret'\n")
        index(src)

    return (fill, list(TREE), None, {}, "dst")


def main():
    os.makedirs(WORK + "/home", exist_ok=True)
    with open(WORK + "/home/.gitconfig", "w") as out:
        out.write("[user]\n\tname = Проверка\n\temail = check@example.invalid\n[gc]\n\tauto = 0\n[merge]\n")
    total = bad = 0
    for name in WANTED or list(CASES):
        if name.startswith("fuzz:"):
            _, seed, count = name.split(":")
            for number in range(int(seed), int(seed) + int(count)):
                total += 1
                bad += check(f"fuzz:{number}:1", random_case(number)) > 0
            continue
        if name.startswith("damage:"):
            _, seed, count = name.split(":")
            for number in range(int(seed), int(seed) + int(count)):
                total += 1
                trouble = damaged(number)
                if trouble:
                    bad += 1
                    print(f"! damage:{number}:1 {trouble}")
            print(f"коды выхода порта: {KINDS}")
            continue
        total += 1
        found = real_case(name[5:]) if name.startswith("real:") else CASES[name]
        bad += check(name, found) > 0
    print(f"случаев {total}, с расхождениями {bad}")


main()
