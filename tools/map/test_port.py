"""Проверки той части карты, которая читает порт на Rattle: выгрузка индекса, разбор исходников, сравнение с оригиналом.

    python3 -m unittest discover tools/map -p 'test_*.py'
"""

from __future__ import annotations

import contextlib
import io
import json
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import compare_port  # noqa: E402
from cimap import dbdump, index_checks, issues, port_scan, stands  # noqa: E402

FILES = "CREATE TABLE files (id INTEGER PRIMARY KEY, path TEXT, content_hash TEXT, language TEXT, lines_total INTEGER, file_size INTEGER)"
FUNCTIONS = "CREATE TABLE functions (id INTEGER PRIMARY KEY, file_id INTEGER, name TEXT, line_start INTEGER, line_end INTEGER)"


def lines(bsl: bool | None = None, known: tuple = (1, 2), words_ok: bool = True, end: int = 2) -> list[dict]:
    return [{"bsl": bsl}, {"schema": [FILES, FUNCTIONS]}, {"table": "files", "columns": ["id", "path", "content_hash", "language", "lines_total", "file_size"], "rows": [[1, "a.py", "h", "python", 9, 3]]},
            {"table": "functions", "columns": ["id", "file_id", "name", "line_start", "line_end"], "rows": [[1, 1, "one", 1, 2]]},
            {"table": "functions", "columns": ["id", "file_id", "name", "line_start", "line_end"], "rows": [[2, 1, "two", 1, end]]},
            {"check": "file", "table": "files", "title": "Файл цел", "ok": True, "actual": "ok"},
            {"check": "fts.functions", "table": "functions", "title": "Слова", "ok": words_ok, "actual": "ok" if words_ok else "расхождений 1"}, {"known": "functions", "rows": list(known)}]


class Dump(unittest.TestCase):
    @contextlib.contextmanager
    def port(self, text: str, code: int = 0):
        """Репозиторий с индексом порта и программа выгрузки, которая печатает заданное."""
        with tempfile.TemporaryDirectory() as tmp:
            repo, program = Path(tmp, "repo"), Path(tmp, "dump")
            (repo / ".code-index").mkdir(parents=True)
            (repo / ".code-index/index.rattle").write_bytes(b"x")
            (repo / "a.py").write_bytes(b"abc")
            Path(tmp, "out").write_text(text, encoding="utf-8")
            program.write_text(f"#!/bin/sh\ncat '{tmp}/out'\necho беда >&2\nexit {code}\n", encoding="utf-8")
            program.chmod(0o755)
            with mock.patch.object(dbdump, "DUMPER", program):
                yield repo

    def facts(self, repo: Path) -> dict[str, bool]:
        conn, tmp = dbdump.open_copy(repo)
        try:
            return {k: ok for k, _t, _n, ok, _w, _g in index_checks.integrity_facts(conn, repo)}
        finally:
            dbdump.close_copy(conn, tmp)

    @staticmethod
    def text(rows: list[dict]) -> str:
        return "".join(json.dumps(r, ensure_ascii=False) + "\n" for r in rows)

    def test_tables(self) -> None:
        with self.port(self.text(lines())) as repo:
            got = dbdump.dump(repo)
            self.assertEqual({k: len(v) for k, v in got.items()}, {"files": 1, "functions": 2, dbdump.CHECKS: 0})
            self.assertIn("file:a.py", got["functions"][0])
            self.assertEqual({k for k, ok in self.facts(repo).items() if not ok}, set())

    def test_damage_is_seen(self) -> None:
        for kind, want in ((dict(known=(1,)), "ftscount.fts_functions"), (dict(words_ok=False), "fts.fts_functions"), (dict(end=99), "ranges.functions")):
            with self.subTest(kind), self.port(self.text(lines(**kind))) as repo:
                self.assertEqual({k for k, ok in self.facts(repo).items() if not ok}, {want})
        with self.port(self.text(lines(words_ok=False))) as repo:
            self.assertEqual(dbdump.dump(repo)[dbdump.CHECKS], ["fts.fts_functions: расхождений 1"], "разошедшийся поиск виден и при сравнении двух индексов")

    def test_unreadable_index(self) -> None:
        with self.port("", 3) as repo, self.assertRaisesRegex(sqlite3.Error, "код 3: беда"):
            dbdump.open_copy(repo)
        with tempfile.TemporaryDirectory() as tmp, self.assertRaises(FileNotFoundError):
            dbdump.open_copy(Path(tmp))

    def test_ready(self) -> None:
        """Стенд ждёт, пока демон достроит данные 1С: до этого в них нет ни объектов, ни графа."""
        for state, want in ((None, False), (False, False), (True, True)):
            with self.subTest(state), self.port(self.text(lines(state))) as repo:
                self.assertEqual((stands.complete(repo, True), stands.complete(repo, False)), (want, True))


class Sources(unittest.TestCase):
    def test_every_table_is_read_and_filled(self) -> None:
        """Таблица, которой нет в сопоставлении, выпала бы из карты молча."""
        self.assertEqual(set(port_scan.FIELDS.values()) | set(port_scan.MAKERS), set(port_scan.READS))

    def test_original_is_not_the_port(self) -> None:
        root = HERE.parents[1]
        self.assertEqual((port_scan.is_port(root / "rattle"), port_scan.is_port(root)), (True, False))

    def test_links_never_lead_to_the_original(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp, "rattle")
            root.mkdir()
            git = lambda *args: subprocess.run(["git", "-C", tmp, "-c", "user.name=t", "-c", "user.email=t@t", *args], check=True, capture_output=True)  # noqa: E731
            self.assertEqual(port_scan.code_url(root), "", "не репозиторий")
            git("init", "-q")
            Path(root, "x").write_text("")
            git("add", "-A")
            git("commit", "-q", "-m", "x")
            self.assertEqual(port_scan.code_url(root), "", "адреса нет")
            for url in ("https://github.com/one/two.git", "git@github.com:one/two.git", "https://token@github.com/one/two"):
                git("remote", "add", "origin", url)
                self.assertRegex(port_scan.code_url(root), r"^https://github\.com/one/two/blob/[0-9a-f]{40}/rattle$", url)
                git("remote", "remove", "origin")


class Compare(unittest.TestCase):
    def run_on(self, old: dict[str, str], new: dict[str, str], accepted: dict[str, str] | None = None) -> tuple[int, list[str]]:
        with tempfile.TemporaryDirectory() as tmp:
            for name, checks in (("old", old), ("new", new)):
                area = lambda i: "source" if i.startswith("source") else "index" if i.startswith("integrity") else "answer"  # noqa: E731
                Path(tmp, name).write_text(json.dumps({"checks": [{"id": i, "status": s, "area": area(i), "title": i} for i, s in checks.items()]}), encoding="utf-8")
            Path(tmp, "accepted_port.json").write_text(json.dumps(accepted or {}), encoding="utf-8")
            out = io.TextIOWrapper(io.BytesIO(), encoding="utf-8")
            with mock.patch.object(compare_port, "HERE", Path(tmp)), mock.patch.object(sys, "argv", ["x", "--reports", f"{tmp}/old", f"{tmp}/new", "--out", tmp]), contextlib.redirect_stdout(out):
                code = compare_port.main()
            return code, [x["id"] for x in json.loads(Path(tmp, "port-diff.json").read_text(encoding="utf-8"))]

    def test_verdict(self) -> None:
        good = {"a": "pass", "integrity.poly.sqlite": "pass", "source.x": "pass"}
        same = {"a": "pass", "integrity.poly.file": "pass"}
        for new, accepted, want in ((same, {}, (0, [])), ({**same, "a": "fail"}, {}, (1, ["a"])), ({**same, "a": "fail"}, {"a": "намеренно"}, (0, [])), ({"a": "pass"}, {}, (1, ["integrity.poly.sqlite"])),
                                    ({**same, "own": "fail"}, {}, (1, ["own"])), ({**same, "own": "skip"}, {}, (0, []))):
            with self.subTest(new=new, accepted=accepted):
                self.assertEqual(self.run_on(good, new, accepted), want)


class Fixtures(unittest.TestCase):
    def test_issue_files(self) -> None:
        """Замены в эталоне сработали: иначе проверка регистра прошла бы и на ошибке."""
        files = issues.cf_files()
        self.assertIn(">приоткрытии<", files["Documents/ЗаказКлиента/Forms/ФормаДокумента/Ext/Form.xml"])
        self.assertIn("ОбщегоНазначения.призаписиконтрагента", files["EventSubscriptions/ПриЗаписиКонтрагента.xml"])
        self.assertIn("<Subsystem>Продажи</Subsystem>", files["Configuration.xml"])


if __name__ == "__main__":
    unittest.main()
