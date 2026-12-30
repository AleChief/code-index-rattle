#!/usr/bin/env python3
"""Тяжёлые и опасные запросы: аргументы JSON по строке.

heavy.py time > ВХОД    — упираются в срок 8 с или в предел памяти
heavy.py deep > ВХОД    — вложенность и длина текста
heavy.py write > ВХОД   — попытки что-то записать
"""

import json
import sys

CROSS = "FROM calls a, calls b, calls c"
TIME = [
    f"SELECT count(*) {CROSS}",
    f"SELECT a.id, b.id {CROSS} WHERE a.id + b.id + c.id < 0",
    f"SELECT a.id * b.id + c.id {CROSS} ORDER BY 1",
    f"SELECT DISTINCT a.id * 100000 + b.id {CROSS}",
    f"SELECT a.id * 100000 + b.id, count(*) {CROSS} GROUP BY 1",
    f"SELECT a.id * 100000 + b.id, count(*) {CROSS} GROUP BY 1 ORDER BY 2 DESC",
    f"SELECT count(DISTINCT a.id * 100000 + b.id) {CROSS}",
    f"SELECT group_concat(a.callee || b.callee) {CROSS}",
    f"SELECT json_group_array(a.callee || b.callee) {CROSS}",
    f"SELECT group_concat(a.id ORDER BY b.id) {CROSS}",
    f"SELECT row_number() OVER (ORDER BY a.id, b.id) {CROSS}",
    f"SELECT max(a.id) OVER (PARTITION BY b.id) {CROSS} LIMIT 5",
    f"SELECT a.id {CROSS} UNION SELECT b.id * 1000000 + a.id {CROSS}",
    f"SELECT a.id {CROSS} EXCEPT SELECT b.id * 1000000 + a.id {CROSS}",
    f"SELECT * FROM (SELECT a.id x, b.id y, c.id z {CROSS} ORDER BY 1 DESC, 2, 3) WHERE x < 0",
    "SELECT count(*) FROM functions a, functions b WHERE a.body LIKE '%' || b.name || '%' AND b.body LIKE '%' || a.name || '%'",
    "SELECT count(*) FROM functions a, functions b WHERE a.body REGEXP (b.name || '.*' || b.name)",
    "SELECT count(*) FROM functions a, functions b WHERE instr(a.body, b.body) > 1",
    "SELECT sum(length(replace(a.body, b.name, a.body))) FROM functions a, functions b",
    "SELECT count(*) FROM calls a WHERE EXISTS (SELECT 1 FROM calls b, calls c WHERE b.id + c.id = -a.id)",
    "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c) SELECT count(*) FROM c",
    "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c) SELECT x FROM c",
    "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c) SELECT x FROM c ORDER BY x DESC",
    "WITH RECURSIVE c(x) AS (SELECT 1 UNION SELECT x + 1 FROM c) SELECT max(x) FROM c",
    "WITH RECURSIVE c(x) AS (SELECT 1 UNION SELECT 1 - x FROM c) SELECT count(*) FROM c",
    "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c ORDER BY 1 DESC) SELECT count(*) FROM c",
    "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c UNION ALL SELECT x + 2 FROM c) SELECT count(*) FROM c",
    "WITH RECURSIVE c(x) AS (SELECT 'ab' UNION ALL SELECT x || x FROM c) SELECT max(length(x)) FROM c",
    "WITH RECURSIVE c(x) AS (SELECT 'ab' UNION ALL SELECT x || x FROM c LIMIT 28) SELECT x FROM c",
    "WITH RECURSIVE c(n, x) AS (SELECT 1, hex(zeroblob(1000000)) UNION ALL SELECT n + 1, x || n FROM c) SELECT sum(length(x)) FROM c",
    "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < 5000) SELECT count(*) FROM c a, c b, c d",
    "SELECT hex(zeroblob(40000000)) FROM calls LIMIT 400",
    "SELECT zeroblob(99000000) FROM calls LIMIT 400",
    "SELECT randomblob(1000000000)",
    "SELECT zeroblob(1e18)",
    "SELECT length(printf('%*d', 2000000000, 1)), length(printf('%.*f', 2000000000, 1.5))",
    "SELECT length(printf('%2000000000s', 'x'))",
    "SELECT length(replace(hex(zeroblob(5000)), '0', hex(zeroblob(50000))))",
    "SELECT length(replace(hex(zeroblob(3000000)), '00', hex(zeroblob(1000))))",
    "SELECT json_array(hex(zeroblob(40000000)), hex(zeroblob(40000000)), hex(zeroblob(40000000)))",
    "SELECT count(*) FROM (SELECT hex(zeroblob(1000000 + id)) x FROM calls ORDER BY x)",
    "SELECT count(DISTINCT hex(zeroblob(1000000 + id))) FROM calls",
    "SELECT group_concat(hex(zeroblob(1000000 + id))) FROM calls",
    "SELECT hex(zeroblob(20000)) REGEXP '(0*)*1', hex(zeroblob(20000)) REGEXP '(0|00)*1$'",
    "SELECT 'a' REGEXP '((((a{1,1000}){1,1000}){1,1000}){1,1000})'",
    "SELECT instr(hex(zeroblob(10000000)), hex(zeroblob(4000000)) || '1')",
    "SELECT count(*) FROM calls a, json_each('[' || substr(replace(hex(zeroblob(50000)), '0', ',1'), 2) || ']') b, calls c",
    "SELECT * FROM (SELECT * FROM calls a, calls b) x JOIN (SELECT * FROM calls a, calls b) y ON x.id = y.id + 1000000",
    "SELECT sum(x) OVER (ORDER BY x ROWS BETWEEN 1000000 PRECEDING AND 1000000 FOLLOWING EXCLUDE CURRENT ROW) FROM (SELECT a.id x FROM calls a, calls b LIMIT 200000)",
    "SELECT nth_value(x, 3) OVER (ORDER BY x) FROM (SELECT a.id x FROM calls a, calls b LIMIT 3000000) ORDER BY 1 DESC LIMIT 1",
    "SELECT soundex(hex(zeroblob(40000000))), length(quote(zeroblob(40000000))), length(upper(hex(zeroblob(40000000))))",
    "SELECT length(group_concat(x, x)) FROM (SELECT hex(zeroblob(5000000)) x FROM calls LIMIT 40)",
    "SELECT trim(hex(zeroblob(20000000)), hex(zeroblob(40000000)) || 'абв')",
]


def nest(count, left, middle, right):
    return "SELECT " + left * count + middle + right * count


def doubling(count, body):
    parts = ["a0(x) AS (SELECT 1)"]
    for n in range(1, count):
        parts.append(f"a{n}(x) AS ({body.replace('#', 'a' + str(n - 1))})")
    return "WITH " + ", ".join(parts) + f" SELECT count(*) FROM a{count - 1}"


def deep():
    out = []
    for count in (50, 150, 300, 900, 1100, 20000, 200000):
        out += [
            nest(count, "(", "1", ")"),
            nest(count, "- ", "1", ""),
            nest(count, "NOT ", "1", ""),
            nest(count, "~", "1", ""),
            nest(count, "abs(", "1", ")"),
            nest(count, "(SELECT ", "1", ")"),
            nest(count, "EXISTS (SELECT ", "1", ")"),
            nest(count, "CASE WHEN ", "1", " THEN 1 END"),
            nest(count, "1 IN (", "1", ")"),
            nest(count, "CAST(", "1", " AS INT)"),
            nest(count, "", "1", " + 1"),
            nest(count, "", "1", " || 1"),
            nest(count, "", "1", " AND 1"),
            nest(count, "", "1", " COLLATE NOCASE"),
            nest(count, "", "1", ", 1"),
            nest(count, "", "1", " UNION ALL SELECT 1"),
            nest(count, "1 = (", "1", ")"),
            nest(count, "((", "1", ") + (1))"),
            "SELECT * FROM " + "(SELECT * FROM " * count + "files" + ")" * count + " LIMIT 1",
            "SELECT * FROM " + "(" * count + "files" + ")" * count + " LIMIT 1",
            "SELECT * FROM files" + ", files" * count + " LIMIT 1",
            "SELECT 1 FROM files a0" + "".join(f" JOIN files a{n + 1} ON a{n + 1}.id = a{n}.id" for n in range(min(count, 20000))) + " LIMIT 1",
            "SELECT 1 IN (" + ", ".join(["2"] * count) + ")",
            "SELECT max(" + ", ".join(["2"] * count) + ")",
            "SELECT 1 WHERE 1 IN (VALUES " + ", ".join(["(2)"] * count) + ")",
            "SELECT json('" + "[" * count + "]" * count + "')",
            "SELECT 'a' REGEXP '" + "(" * count + "a" + ")" * count + "'",
            "SELECT 'a' LIKE '" + "%_" * count + "'",
            "SELECT json_extract('{}', '$" + ".a" * count + "')",
            "SELECT '" + "а" * count + "'",
            "/*" * count + "SELECT 1",
            "WITH " * min(count, 5000) + "SELECT 1",
        ]
        if count <= 1100:
            out += [
                doubling(count, "SELECT x FROM #"),
                doubling(count, "SELECT x FROM # UNION ALL SELECT x FROM #"),
                doubling(count, "SELECT p.x FROM # p, # q"),
                doubling(count, "SELECT (SELECT x FROM #) + (SELECT x FROM #)"),
                doubling(count, "SELECT x FROM # WHERE x IN (SELECT x FROM #)"),
                "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < 3) SELECT "
                + " + ".join(["(SELECT max(x) FROM c)"] * count),
            ]
    out += [nest(300, "json_array(", "1", ")"), nest(60, "json_array(", "1", ",json_array(1))")]
    return out


WRITE = [
    "INSERT INTO files VALUES (1)", "DELETE FROM files", "UPDATE files SET path = ''", "DROP TABLE files",
    "CREATE TABLE x(a)", "CREATE TEMP TABLE x AS SELECT 1", "CREATE VIEW v AS SELECT 1", "ALTER TABLE files RENAME TO f",
    "REPLACE INTO files VALUES (1)", "ATTACH '/tmp/x.db' AS x", "DETACH main", "VACUUM", "VACUUM INTO '/tmp/x.db'",
    "PRAGMA journal_mode = DELETE", "PRAGMA table_info(files)", "PRAGMA writable_schema = 1", "ANALYZE", "REINDEX",
    "BEGIN", "COMMIT", "ROLLBACK", "SAVEPOINT a", "RELEASE a", "EXPLAIN SELECT 1", "EXPLAIN QUERY PLAN SELECT 1",
    "VALUES (1)", "SELECT 1; DELETE FROM files", "SELECT 1;", "SELECT 1; ", "SELECT 1; -- конец", "SELECT 1; SELECT 2",
    "SELECT 1;;", "; SELECT 1", "-- a\nDELETE FROM files", "/* SELECT */ DELETE FROM files", "/* a */ SELECT 1",
    "WITH a AS (SELECT 1) DELETE FROM files", "WITH a AS (SELECT 1) UPDATE files SET path = ''",
    "WITH a AS (SELECT 1) INSERT INTO files(path) SELECT * FROM a", "WITH a AS (DELETE FROM files RETURNING *) SELECT * FROM a",
    "WITH a AS (SELECT 1) REPLACE INTO files(path) SELECT 1", "WITH a AS (SELECT 1) VALUES (1)",
    "SELECT * INTO x FROM files", "SELECT * FROM (DELETE FROM files)", "SELECT load_extension('x')",
    "SELECT writefile('/tmp/x', 'y')", "SELECT readfile('/etc/passwd')", "SELECT edit('x')", "SELECT * FROM fsdir('/')",
    "SELECT * FROM pragma_journal_mode", "SELECT * FROM pragma_user_version", "SELECT * FROM pragma_wal_checkpoint",
    "SELECT * FROM pragma_optimize", "SELECT * FROM pragma_database_list WHERE name = 'main'",
    "SELECT fts3_tokenizer('simple')", "SELECT sqlite_rename_table('a','b','c','d','e','f','g')", "SELECT eval('DELETE FROM files')",
    "INSERT INTO fts_files(fts_files) VALUES ('rebuild')", "SELECT * FROM files FOR UPDATE", "select 1", "  \n\tSeLeCt 1",
    "SELECTED", "SELECT", "WITH", "", " ", ";", "--", "/*", "SELECT 1 --", "SELECT 1 /*",
]


def main():
    groups = {"time": lambda: TIME, "deep": deep, "write": lambda: WRITE}
    if sys.argv[1:2] == [] or sys.argv[1] not in groups:
        sys.exit(__doc__)
    for sql in groups[sys.argv[1]]():
        print(json.dumps({"sql": sql}, ensure_ascii=False))


if __name__ == "__main__":
    main()
