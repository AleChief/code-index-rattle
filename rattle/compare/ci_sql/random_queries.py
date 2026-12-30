#!/usr/bin/env python3
"""Случайные запросы по грамматике для сверки bsl_sql: аргументы JSON по строке.

random_queries.py БАЗА ЗЕРНО СКОЛЬКО > ВХОД

БАЗА нужна только для имён столбцов и образцов значений. Каждый третий запрос берёт
строки из маленьких таблиц WITH со значениями разных типов, остальные — из таблиц базы.
Порядок строк задан: `ORDER BY` перечисляет все столбцы ответа.
"""

import json
import random
import sqlite3
import sys

SKIP = {"index_state", "module_variable_state", "sqlite_stat1", "sqlite_stat4", "sqlite_sequence", "embedding_meta"}
HIDE = {"content_blob", "updated_at", "body", "indexed_at"}
LINKS = [
    ("files", "id", "functions", "file_id"),
    ("files", "id", "variables", "file_id"),
    ("files", "id", "imports", "file_id"),
    ("files", "id", "file_contents", "file_id"),
    ("files", "id", "text_contents", "file_id"),
    ("files", "path", "metadata_modules", "code_path"),
    ("files", "path", "metadata_code_usages", "file_path"),
    ("functions", "name", "exported_procs", "name"),
    ("functions", "name", "variables", "name"),
    ("metadata_objects", "full_name_key", "data_links", "to_object_key"),
    ("metadata_objects", "full_name", "data_links", "from_object"),
    ("metadata_objects", "full_name_key", "metadata_code_usages", "object_ref_key"),
    ("metadata_objects", "full_name_key", "role_rights", "object_name_key"),
    ("metadata_objects", "name", "exported_procs", "owner"),
    ("role_rights", "role_name", "role_rights_flags", "role_name"),
    ("role_rights", "object_name", "role_rights_details", "object_name"),
    ("metadata_modules", "object_name", "metadata_objects", "name"),
]
VALUES = [
    "NULL", "0", "1", "2", "3", "-1", "10", "7", "100", "9223372036854775807", "-9223372036854775808",
    "0.5", "1.0", "-2.5", "1e3", "0.1", "3.0", "1e300", "9007199254740993", "''", "'a'", "'A'", "'b'", "'ab'",
    "'10'", "'1'", "' 1 '", "'1.0'", "'1e1'", "'-3'", "'abc'", "'aBc'", "'Документ'", "'документ'", "'Ёж'",
    "'a%b'", "'0x10'", "'null'", "x'61'", "x''", "x'00ff'", "x'31'",
]
UNARY = ["abs", "length", "lower", "upper", "typeof", "trim", "ltrim", "rtrim", "quote", "hex", "unicode",
         "octet_length", "sign", "round", "soundex", "likely", "json_quote", "json_valid", "date"]
BINARY = ["ifnull", "nullif", "instr", "substr", "round", "min", "max", "coalesce", "concat", "iif",
          "trim", "ltrim", "rtrim", "json_array", "strftime", "printf"]
BOUNDS = ["UNBOUNDED PRECEDING AND CURRENT ROW", "1 PRECEDING AND 1 FOLLOWING",
          "CURRENT ROW AND UNBOUNDED FOLLOWING", "2 PRECEDING AND 1 PRECEDING",
          "UNBOUNDED PRECEDING AND UNBOUNDED FOLLOWING"]


class Table:
    def __init__(self, name, columns, samples, rows):
        self.name, self.columns, self.samples, self.rows = name, columns, samples, rows


def quoted(value):
    if value is None:
        return "NULL"
    if isinstance(value, (int, float)):
        return repr(value)
    if isinstance(value, bytes):
        return "x'" + value.hex() + "'"
    return "'" + value.replace("'", "''") + "'"


def read_tables(path):
    db = sqlite3.connect(f"file:{path}?mode=ro&immutable=1", uri=True)
    out = {}
    names = db.execute("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'fts%' ORDER BY 1")
    for (name,) in names.fetchall():
        rows = db.execute(f"SELECT count(*) FROM {name}").fetchone()[0]
        if name in SKIP or rows == 0:
            continue
        columns = [r[0] for r in db.execute("SELECT name FROM pragma_table_xinfo(?)", (name,)) if r[0] not in HIDE]
        found = db.execute(f"SELECT {', '.join(columns)} FROM {name} WHERE rowid % ? = 0 LIMIT 40",
                           (max(rows // 40, 1),))
        samples = {column: [] for column in columns}
        for row in found.fetchall():
            for column, value in zip(columns, row):
                if not isinstance(value, str) or len(value) <= 60 and "\n" not in value:
                    samples[column].append(quoted(value))
        out[name] = Table(name, columns, samples, rows)
    return out


class Maker:
    def __init__(self, tables, seed):
        self.r = random.Random(seed)
        self.tables = tables
        self.with_tables = []

    def pick(self, items):
        return self.r.choice(items)

    def chance(self, percent):
        return self.r.randrange(100) < percent

    # --- выражения -----------------------------------------------------------------

    def column(self, scope):
        alias, table = self.pick(scope)
        column = self.pick(table.columns)
        return f"{alias}.{column}", table.samples.get(column) or VALUES

    def value(self, scope):
        """Столбец или постоянная."""
        if scope and self.chance(75):
            return self.column(scope)[0]
        return self.pick(VALUES)

    def scalar(self, scope, depth):
        if depth <= 0 or self.chance(25):
            return self.value(scope)
        d = depth - 1
        kind = self.r.randrange(17)
        a = self.scalar(scope, d)
        if kind <= 3:
            sign = self.pick(["+", "-", "*", "/", "%", "||", "&", "|", "<<", ">>"])
            return f"({a} {sign} {self.scalar(scope, d)})"
        if kind <= 6:
            return f"{self.pick(UNARY)}({a})"
        if kind <= 9:
            return self.binary(scope, a, d)
        if kind == 10:
            return f"CAST({a} AS {self.pick(['INTEGER', 'TEXT', 'REAL', 'NUMERIC', 'BLOB', 'INT'])})"
        if kind == 11:
            other = f" ELSE {self.scalar(scope, d)}" if self.chance(70) else ""
            if self.chance(50):
                return f"CASE WHEN {self.condition(scope, d)} THEN {a}{other} END"
            return f"CASE {a} WHEN {self.scalar(scope, d)} THEN {self.scalar(scope, d)}{other} END"
        if kind == 12:
            return f"({self.condition(scope, d)})"
        if kind == 13:
            return f"{self.pick(['- ', '+', '~'])}{a}"
        if kind == 14 and scope:
            return self.subquery(scope)
        if kind == 15:
            return f"replace({a}, {self.scalar(scope, d)}, {self.scalar(scope, 0)})"
        return a

    def binary(self, scope, a, d):
        b = self.scalar(scope, d)
        name = self.pick(BINARY)
        if name == "substr" and self.chance(50):
            return f"substr({a}, {self.r.randint(-3, 4)}, {self.r.randint(-3, 5)})"
        if name == "iif":
            return f"iif({self.condition(scope, d)}, {a}, {b})"
        if name == "strftime":
            return f"strftime({self.pick(['%Y-%m-%d', '%H:%M', '%s', '%j %w'])!r}, {a})"
        if name == "printf":
            return f"printf({self.pick(['%d|%s', '%5s|%-6s', '%g|%x', '%.3f|%q', '%e|%c'])!r}, {a}, {b})"
        return f"{name}({a}, {b})"

    def about_sample(self, scope, kind):
        """Условие со значением, которое в столбце встречается."""
        name, samples = self.column(scope)
        sample = self.pick(samples)
        if kind <= 3:
            return f"{name} {self.pick(['=', '=', '=', '<', '>', '<=', '>=', '<>', 'IS', 'IS NOT'])} {sample}"
        if kind == 4:
            items = ", ".join(self.pick(samples) for _ in range(self.r.randint(0, 5)))
            return f"{name} {self.pick(['IN', 'NOT IN'])} ({items})"
        if kind == 5:
            return f"{name} {self.pick(['BETWEEN', 'NOT BETWEEN'])} {sample} AND {self.pick(samples)}"
        text = sample.strip("'").replace("'", "") if sample.startswith("'") else "1"
        if not text:
            return f"{name} IS NOT NULL"
        if kind == 6:
            start = self.r.randrange(len(text))
            part = text[start : start + self.r.randint(1, 4)]
            mark = self.pick(["%{}%", "{}%", "%{}", "_{}%", "{}"]).format(part)
            return f"{name} {self.pick(['LIKE', 'NOT LIKE'])} '{mark}'"
        return f"{name} GLOB '{text[: self.r.randint(1, 5)].replace('[', '?')}*'"

    def condition(self, scope, depth):
        d = depth - 1
        kind = self.r.randrange(20)
        if scope and kind <= 7:
            return self.about_sample(scope, kind)
        if kind <= 9:
            return f"{self.scalar(scope, d)} IS {self.pick(['', 'NOT '])}NULL"
        if depth > 0 and kind <= 13:
            return f"({self.condition(scope, d)} {self.pick(['AND', 'OR'])} {self.condition(scope, d)})"
        if depth > 0 and kind == 14:
            return f"NOT {self.condition(scope, d)}"
        if depth > 0 and kind == 15 and scope:
            return self.exists(scope, d)
        if depth > 0 and kind == 16:
            sign = self.pick(["=", "<", ">=", "IS"])
            pairs = [f"({self.value(scope)}, {self.value(scope)})" for _ in range(2)]
            return f"{pairs[0]} {sign} {pairs[1]}"
        sign = self.pick(["=", "<", ">", "<=", ">=", "<>", "IS", "IS NOT", "=="])
        collate = self.pick(["", "", "", " COLLATE NOCASE", " COLLATE RTRIM", " COLLATE BINARY"])
        return f"{self.scalar(scope, d)} {sign} {self.scalar(scope, d)}{collate}"

    def links(self, table):
        both = LINKS + [(c, d, a, b) for a, b, c, d in LINKS]
        return [(t, a, b) for x, a, t, b in both if x == table.name and x in self.tables and t in self.tables]

    def inner(self, scope):
        """Таблица коррелированного подзапроса и условие связи."""
        alias = f"s{self.r.randrange(1000)}"
        outer_alias, outer = self.pick(scope)
        links = self.links(outer)
        if links and self.chance(80):
            table, left, right = self.pick(links)
            table = self.tables[table]
            on = f"{alias}.{right} = {outer_alias}.{left}"
        else:
            table = self.pick([t for t in self.tables.values() if t.rows < 600] + self.with_tables * 3)
            on = f"{alias}.{self.pick(table.columns)} = {outer_alias}.{self.pick(outer.columns)}"
        if self.chance(30):
            on += f" AND {self.condition([(alias, table)], 1)}"
        return alias, table, on

    def exists(self, scope, depth):
        alias, table, on = self.inner(scope)
        if self.chance(40):
            outer_alias, outer = self.pick(scope)
            where = f" WHERE {self.condition([(alias, table)], 1)}" if self.chance(50) else ""
            return (f"{outer_alias}.{self.pick(outer.columns)} {self.pick(['IN', 'NOT IN'])} "
                    f"(SELECT {alias}.{self.pick(table.columns)} FROM {table.name} {alias}{where})")
        return f"{self.pick(['', 'NOT '])}EXISTS (SELECT 1 FROM {table.name} {alias} WHERE {on})"

    def subquery(self, scope):
        alias, table, on = self.inner(scope)
        column = f"{alias}.{self.pick(table.columns)}"
        if self.chance(75):
            return f"(SELECT {self.aggregate([(alias, table)], 1)} FROM {table.name} {alias} WHERE {on})"
        order = f"{column}{self.pick(['', ' DESC'])}"
        return f"(SELECT {column} FROM {table.name} {alias} WHERE {on} ORDER BY {order} LIMIT 1)"

    def aggregate(self, scope, depth):
        a = self.scalar(scope, depth)
        kind = self.r.randrange(12)
        if kind == 0:
            return "count(*)"
        tail = f" FILTER (WHERE {self.condition(scope, 1)})" if self.chance(20) else ""
        distinct = "DISTINCT " if self.chance(25) else ""
        if kind <= 3:
            return f"count({distinct}{a}){tail}"
        if kind <= 7:
            return f"{self.pick(['min', 'max'])}({a}){tail}"
        if kind <= 9:
            return f"{self.pick(['sum', 'total', 'avg'])}({distinct}{a}){tail}"
        if kind == 10:
            return f"group_concat({a}, '|' ORDER BY {a}){tail}"
        return f"json_group_array({a} ORDER BY {a}){tail}"

    def window(self, scope):
        """Оконная функция. Где ответ зависит от порядка равных строк, порядок дополнен столбцами."""
        name = self.pick(["row_number()", "rank()", "dense_rank()", "ntile(3)", "lag", "lead", "first_value",
                          "last_value", "nth_value", "agg", "agg", "agg", "agg"])
        total = name not in ("rank()", "dense_rank()", "agg") or self.chance(50)
        if name == "agg":
            a = self.scalar(scope, 1)
            name = self.pick(["count(*)", f"count({a})", f"min({a})", f"max({a})", f"sum({a})", f"total({a})"])
        elif name in ("lag", "lead"):
            name = f"{name}({self.value(scope)}{self.pick(['', ', 2', f', 1, {self.value(scope)}'])})"
        elif name == "nth_value":
            name = f"nth_value({self.value(scope)}, {self.r.randint(1, 3)})"
        elif not name.endswith(")"):
            name = f"{name}({self.value(scope)})"
        order = [self.scalar(scope, 1)] if self.chance(60) else []
        if total:
            for alias, table in scope:
                order += [f"{alias}.{c}" for c in table.columns]
        parts = [f"PARTITION BY {self.scalar(scope, 1)}"] if self.chance(50) else []
        if order:
            parts.append("ORDER BY " + ", ".join(key + self.pick(["", " DESC"]) for key in order))
            if self.chance(40):
                mode = self.pick(["ROWS", "GROUPS"]) if total else "GROUPS"
                exclude = self.pick(["", "", " EXCLUDE CURRENT ROW", " EXCLUDE TIES"]) if total else ""
                parts.append(f"{mode} BETWEEN {self.pick(BOUNDS)}{exclude}")
        return f"{name} OVER ({' '.join(parts)})"

    # --- запросы -------------------------------------------------------------------

    def small_table(self, number):
        columns = ["a", "b", "c", "d"][: self.r.randint(2, 4)]
        pool = self.r.sample(VALUES, 9)
        rows = []
        for _ in range(self.r.randint(1, 9)):
            rows.append("(" + ", ".join(self.pick(pool) for _ in columns) + ")")
        name = f"t{number}"
        self.with_tables.append(Table(name, columns, {c: pool for c in columns}, len(rows)))
        return f"{name}({', '.join(columns)}) AS (VALUES {', '.join(rows)})"

    def join(self, scope, alias):
        """Продолжение FROM: таблица, связанная с одной из уже записанных."""
        outer_alias, outer = self.pick(scope)
        links = self.links(outer)
        kind = self.pick(["JOIN", "JOIN", "LEFT JOIN", "LEFT JOIN", "RIGHT JOIN", "FULL JOIN", "CROSS JOIN"])
        if links and self.chance(85):
            table, left, right = self.pick(links)
            table = self.tables[table]
            on = f"{alias}.{right} = {outer_alias}.{left}"
        else:
            table = self.pick(self.with_tables or [t for t in self.tables.values() if t.rows < 100])
            on = f"{alias}.{self.pick(table.columns)} = {outer_alias}.{self.pick(outer.columns)}"
            shared = [c for c in table.columns if c in outer.columns]
            if shared and len(scope) == 1 and self.chance(25):
                scope.append((alias, table))
                return f" {kind} {table.name} {alias} USING ({self.pick(shared)})"
        scope.append((alias, table))
        if self.chance(25):
            on += f" AND {self.condition(scope, 1)}"
        return f" {kind} {table.name} {alias} ON {on}"

    def froms(self):
        first = self.pick(self.with_tables if self.with_tables and self.chance(70) else list(self.tables.values()))
        scope = [("x", first)]
        text = f"{first.name} x"
        for alias in "yzw"[: self.pick([0, 0, 0, 1, 1, 1, 2, 2, 3])]:
            text += self.join(scope, alias)
        return text, scope

    def core(self, width):
        """SELECT без ORDER BY и LIMIT."""
        text, scope = self.froms()
        text += f" WHERE {self.condition(scope, 2)}" if self.chance(65) else ""
        kind = self.r.randrange(10)
        if kind <= 3:
            distinct = "DISTINCT " if self.chance(25) else ""
            return f"SELECT {distinct}{', '.join(self.scalar(scope, 2) for _ in range(width))} FROM {text}"
        if kind <= 6:
            keys = [self.scalar(scope, 1) for _ in range(self.r.randint(1, 2))]
            columns = [self.pick(keys) if self.chance(35) else self.aggregate(scope, 1) for _ in range(width)]
            having = f" HAVING {self.aggregate(scope, 0)} {self.pick(['>', '<', '<>'])} 2" if self.chance(30) else ""
            return f"SELECT {', '.join(columns)} FROM {text} GROUP BY {', '.join(keys)}{having}"
        if kind <= 8:
            return f"SELECT {', '.join(self.aggregate(scope, 2) for _ in range(width))} FROM {text}"
        columns = [self.window(scope) if self.chance(60) else self.scalar(scope, 1) for _ in range(width)]
        return f"SELECT {', '.join(columns)} FROM {text}"

    def query(self):
        self.with_tables = []
        with_text = ""
        if self.chance(35):
            with_text = "WITH " + ", ".join(self.small_table(n) for n in range(self.r.randint(1, 3))) + " "
        width = self.r.randint(1, 4)
        body = self.core(width)
        for _ in range(self.pick([0, 0, 0, 0, 0, 1, 1, 2])):
            body += f" {self.pick(['UNION', 'UNION ALL', 'EXCEPT', 'INTERSECT'])} {self.core(width)}"
        if self.chance(15):
            names = ", ".join(f"NULL c{n}" for n in range(width))
            body = f"SELECT * FROM (SELECT {names} WHERE 0 UNION ALL SELECT * FROM ({body})) q"
            if self.chance(50):
                body += f" WHERE {self.pick(['c0 IS NOT NULL', 'c0 > 1', 'length(c0) > 2'])}"
        order = ", ".join(str(n + 1) + self.pick(["", "", " DESC", " NULLS LAST"]) for n in range(width))
        body += f" ORDER BY {order}"
        if self.chance(30):
            body += f" LIMIT {self.r.randint(0, 30)}"
            if self.chance(50):
                body += f" OFFSET {self.r.randint(0, 5)}"
        return with_text + body


def main():
    if len(sys.argv) != 4:
        sys.exit(__doc__)
    maker = Maker(read_tables(sys.argv[1]), int(sys.argv[2]))
    for _ in range(int(sys.argv[3])):
        print(json.dumps({"sql": maker.query()}, ensure_ascii=False))


if __name__ == "__main__":
    main()
