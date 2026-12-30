#!/usr/bin/env python3
"""Сверка инструментов 1С порта с оригиналом на настоящей конфигурации.

    cargo build --release
    cargo build --release --manifest-path original/Cargo.toml --target-dir target
    bsl-indexer index КОРЕНЬ
    python3 -I compare.py target/release/original target/release/port ПАПКА КОРЕНЬ...

Оригинал и порт отвечают на одни и те же вызовы по одному индексу: порт получает его
таблицы строками JSON. ПАПКА — для временных файлов, у каждого запуска своя.
`--kind А,Б` оставляет вызовы, в имени которых есть одна из строк, `--show N` — сколько
расхождений каждого вида напечатать, `--calls ФАЙЛ` — готовые вызовы вместо случайных
(их пишет `limits.py`). `fn:*` — привязки 1С для общих инструментов.
"""
import argparse
import collections
import json
import os
import random
import sqlite3
import subprocess
import sys

RU = {
    "Catalog": "Справочник", "Document": "Документ", "Enum": "Перечисление",
    "InformationRegister": "РегистрСведений", "AccumulationRegister": "РегистрНакопления",
    "Report": "Отчет", "DataProcessor": "Обработка", "CommonModule": "ОбщийМодуль",
    "Constant": "Константа", "Role": "Роль", "DefinedType": "ОпределяемыйТип",
}
# Значения не того вида: ни одно не должно ни уронить порт, ни дать другой ответ.
ODD = [None, True, 0, -1, 1.5, "", " ", [], {}, [1, None, "a"], {"a": 1}, "%", "_", "'", "\"",
       "Catalog.", ".", "..", "Catalog.%", "*", "*Multiple", "é", "\u0438\u0306", 10**18]


class Calls:
    def __init__(self, conn, seed):
        self.conn = conn
        self.random = random.Random(seed)
        self.out = []

    def rows(self, sql):
        return self.conn.execute(sql).fetchall()

    def pick(self, sql, count):
        rows = [row[0] if len(row) == 1 else row for row in self.rows(sql)]
        return rows if len(rows) <= count else self.random.sample(rows, count)

    def add(self, kind, args):
        self.out.append({"kind": kind, "args": args})

    def spellings(self, name):
        """То же имя, как его пишут люди: регистр, русский вид, без вида."""
        kind, _, rest = name.partition(".")
        out = [name, name.lower(), name.upper(), rest]
        if kind in RU:
            out.append(RU[kind] + "." + rest)
            out.append((RU[kind] + "." + rest).lower())
        return out

    def odd(self, kind, base, keys):
        """Каждый параметр по очереди получает странное значение."""
        self.add(kind, {})
        for key in keys:
            for value in ODD:
                self.add(kind, {**base, key: value})

    def objects(self, per_kind):
        out = []
        for kind in self.rows("SELECT DISTINCT meta_type FROM metadata_objects ORDER BY 1"):
            names = [row[0] for row in self.conn.execute(
                "SELECT full_name FROM metadata_objects WHERE meta_type=? ORDER BY 1", kind)]
            out += names if len(names) <= per_kind else self.random.sample(names, per_kind)
        return out


def object_calls(calls):
    names = calls.objects(6)
    sections = ["attributes", "tabular_sections", "dimensions", "resources", "addressing_attributes",
                "posting", "enum_values", "predefined", "owners", "value_types", "properties",
                "enum_synonyms", "commands"]
    tool = "get_object_structure"
    for name in names:
        calls.add(tool, {"full_name": name})
        calls.add(tool, {"full_name": name, "include_xml": True})
        calls.add(tool, {"full_name": name, "sections": [calls.random.choice(sections)],
                         "offset": calls.random.choice([0, 1, 5])})
        calls.add(tool, {"full_name": name, "max_response_bytes": calls.random.choice([300, 1500, 6000])})
    for name in calls.random.sample(names, min(20, len(names))):
        for spelled in calls.spellings(name):
            calls.add(tool, {"full_name": spelled})
    for text in ["а", "Пользоват", "ВАРИАНТ", "%", "_", "Отч%", "О_ч", "Users", "нет такого", "ё", "."]:
        for extra in [{}, {"names_only": True}, {"meta_type": "Справочник"}, {"meta_type": "Report"},
                      {"meta_type": "Чушь"}, {"sections": ["attributes"]}, {"max_response_bytes": 9000}]:
            calls.add(tool, {"name_like": text, **extra})
    for _ in range(10):
        some = calls.random.sample(names, min(5, len(names))) + ["Catalog.НетТакого"]
        calls.add(tool, {"full_names": some})
        calls.add(tool, {"full_names": some, "sections": ["properties"], "names_only": True})
        calls.add(tool, {"full_names": some, "max_response_bytes": 4000})
    keys = ["full_name", "full_names", "name_like", "meta_type", "sections", "offset", "names_only",
            "include_xml", "max_response_bytes"]
    calls.odd(tool, {"full_name": names[0]}, keys)
    calls.odd(tool, {"name_like": "а"}, keys)

    tool = "get_object_profile"
    parts = ["structure", "forms", "modules", "data_links"]
    for name in names:
        calls.add(tool, {"full_name": name})
        calls.add(tool, {"full_name": name, "sections": [calls.random.choice(parts)]})
        calls.add(tool, {"full_name": name, "expand": ["forms.handlers", "modules.list"]})
        calls.add(tool, {"full_name": name, "max_response_bytes": calls.random.choice([500, 3000, 8000])})
    for name in calls.random.sample(names, min(20, len(names))):
        for spelled in calls.spellings(name):
            calls.add(tool, {"full_name": spelled})
    calls.odd(tool, {"full_name": names[0]}, ["full_name", "sections", "expand", "max_response_bytes"])


def form_calls(calls):
    tool = "get_form_handlers"
    forms = calls.pick("SELECT owner_full_name, form_name, handlers_json FROM metadata_forms ORDER BY id", 120)
    for owner, form, handlers in forms:
        calls.add(tool, {"owner_full_name": owner, "form_name": form})
        calls.add(tool, {"owner_full_name": owner, "form_name": form, "include_event_xml": True})
        elements = [item.get("element") for item in json.loads(handlers or "[]")]
        for element in sorted({e for e in elements if e})[:2]:
            calls.add(tool, {"owner_full_name": owner, "form_name": form, "element": element})
            calls.add(tool, {"owner_full_name": owner, "element": element.lower()})
    for owner, form, _ in forms[:40]:
        for spelled in calls.spellings(owner):
            calls.add(tool, {"owner_full_name": spelled})
            calls.add(tool, {"owner_full_name": spelled, "form_name": form.lower(),
                             "max_response_bytes": calls.random.choice([500, 2500])})
        calls.add(tool, {"owner_full_name": owner, "form_name": "НетТакой"})
    base = {"owner_full_name": forms[0][0], "form_name": forms[0][1]}
    calls.odd(tool, base, ["owner_full_name", "form_name", "element", "include_event_xml", "max_response_bytes"])


def subscription_calls(calls):
    tool = "get_event_subscriptions"
    rows = calls.pick("SELECT name, event, handler_module, sources_json FROM event_subscriptions ORDER BY id", 60)
    for offset in [0, 10, 50, 90, 1000]:
        for limit in [1, 7, 50, 200, 5000]:
            calls.add(tool, {"offset": offset, "limit": limit})
            calls.add(tool, {"offset": offset, "limit": limit, "include_event_xml": True,
                             "max_response_bytes": calls.random.choice([2000, 9000, 40000])})
    for event in sorted({row[1] for row in rows}) + ["OnWrite", "beforewrite", "Чушь"]:
        for spelled in {event, event.lower(), event.upper()}:
            calls.add(tool, {"event": spelled})
    for _, event, module, sources in rows:
        calls.add(tool, {"handler_module": module})
        calls.add(tool, {"handler_module": module.split(".")[-1].lower(), "event": event})
        items = json.loads(sources or "[]")
        for source in calls.random.sample(items, min(2, len(items))):
            calls.add(tool, {"source": source})
            calls.add(tool, {"source": source, "exact_only": True})
    for name in calls.pick("SELECT full_name FROM metadata_objects WHERE meta_type IN ('Catalog','Document',"
                           "'InformationRegister','Constant','DefinedType') ORDER BY 1", 60):
        for spelled in calls.spellings(name):
            calls.add(tool, {"source": spelled})
        calls.add(tool, {"source": name, "exact_only": True})
    keys = ["event", "exact_only", "handler_module", "include_event_xml", "limit", "max_response_bytes",
            "offset", "source"]
    calls.odd(tool, {}, keys)
    calls.odd(tool, {"source": "Catalog.Пользователи"}, keys)


def link_calls(calls):
    tool = "get_data_links"
    ends = calls.pick("SELECT DISTINCT from_object FROM data_links ORDER BY 1", 60)
    ends += calls.pick("SELECT DISTINCT to_object FROM data_links ORDER BY 1", 60)
    ends += [row[0] for row in calls.rows(
        "SELECT to_object FROM data_links GROUP BY 1 ORDER BY count(*) DESC, 1 LIMIT 12")]
    for name in ends:
        for direction in ["out", "in", "both"]:
            calls.add(tool, {"object": name, "direction": direction,
                             "depth": calls.random.choice([1, 1, 2, 3, 5]),
                             "limit": calls.random.choice([1, 5, 100, 1000])})
        calls.add(tool, {"object": calls.random.choice(calls.spellings(name)),
                         "offset": calls.random.choice([0, 3, 50]),
                         "max_response_bytes": calls.random.choice([1000, 5000, 20000])})
    calls.odd(tool, {"object": ends[0]}, ["object", "direction", "depth", "limit", "offset", "max_response_bytes"])

    tool = "find_data_path"
    for _ in range(250):
        first, second = calls.random.choice(ends), calls.random.choice(ends)
        calls.add(tool, {"from": first, "to": second, "max_depth": calls.random.choice([1, 2, 3, 4, 6, 10]),
                         "through_defined_types": calls.random.random() < 0.4})
    for _ in range(40):
        calls.add(tool, {"from": calls.random.choice(calls.spellings(calls.random.choice(ends))),
                         "to": calls.random.choice(calls.spellings(calls.random.choice(ends)))})
    calls.odd(tool, {"from": ends[0], "to": ends[1]}, ["from", "to", "max_depth", "through_defined_types"])

    tool = "get_register_writers"
    for name in calls.pick("SELECT full_name FROM metadata_objects WHERE meta_type LIKE '%Register' ORDER BY 1", 60):
        for spelled in calls.spellings(name):
            calls.add(tool, {"object": spelled})
    for name in calls.objects(1):
        calls.add(tool, {"object": name})
    calls.odd(tool, {}, ["object"])


def path_calls(calls):
    tool = "find_path_bsl"
    edges = calls.pick("SELECT caller_proc_key, callee_proc_name, callee_proc_key FROM proc_call_graph ORDER BY id", 200)
    for caller, name, key in edges:
        calls.add(tool, {"from": caller, "to": key or name, "max_depth": calls.random.choice([1, 3, 5])})
        calls.add(tool, {"from": caller.split("::")[-1], "to": name.split(".")[-1]})
    for _ in range(150):
        first, second = calls.random.choice(edges), calls.random.choice(edges)
        calls.add(tool, {"from": first[0], "to": second[1], "max_depth": calls.random.choice([2, 3, 4])})
    calls.odd(tool, {"from": edges[0][0], "to": edges[0][1]}, ["from", "to", "max_depth"])


def role_calls(calls):
    tool = "get_role_rights"
    roles = calls.pick("SELECT DISTINCT role_name FROM role_rights ORDER BY 1", 60)
    for role in roles:
        for spelled in [role, role.lower(), "Role." + role, "Роль." + role]:
            calls.add(tool, {"role": spelled})
        calls.add(tool, {"name": role, "limit": calls.random.choice([1, 10, 500]), "offset": calls.random.choice([0, 5])})
    objects = calls.pick("SELECT DISTINCT object_name FROM role_rights ORDER BY 1", 120)
    objects += calls.pick("SELECT DISTINCT object_name FROM role_rights_details ORDER BY 1", 60)
    for name in objects:
        calls.add(tool, {"object": name})
        calls.add(tool, {"full_name": calls.random.choice(calls.spellings(name))})
        calls.add(tool, {"object_name": name, "role": calls.random.choice(roles)})
    for name in calls.objects(3):
        calls.add(tool, {"object": name})
    base = {"object": objects[0]}
    calls.odd(tool, base, ["full_name", "name", "object", "object_name", "role", "limit", "offset"])


def schema_calls(calls):
    tool = "get_dcs_schema"
    rows = calls.rows("SELECT template_full_name, owner_full_name FROM dcs_schemas ORDER BY 1")
    sections = ["data_sets", "fields", "links", "calculated_fields", "totals", "parameters", "variants",
                "nested_schemas"]
    for template, owner in rows:
        for spelled in calls.spellings(template) + calls.spellings(owner):
            calls.add(tool, {"full_name": spelled})
        calls.add(tool, {"full_name": template, "include_query": False})
        for section in sections:
            calls.add(tool, {"full_name": template, "sections": [section]})
        for budget in [700, 3000, 12000, 40000]:
            calls.add(tool, {"full_name": template, "max_response_bytes": budget})
    for name in calls.objects(2):
        calls.add(tool, {"full_name": name})
    calls.odd(tool, {"full_name": rows[0][0]}, ["full_name", "sections", "include_query", "max_response_bytes"])


def reference_calls(calls):
    tool = "find_references"
    names = calls.pick("SELECT DISTINCT object_ref FROM metadata_code_usages ORDER BY 1", 100)
    names += [row[0] for row in calls.rows(
        "SELECT object_ref FROM metadata_code_usages GROUP BY 1 ORDER BY count(*) DESC, 1 LIMIT 25")]
    names += calls.pick("SELECT DISTINCT to_object FROM data_links ORDER BY 1", 40)
    names += calls.objects(3)
    for name in names:
        calls.add(tool, {"object": name})
        section = calls.random.choice(["data_refs", "code_usages", "role_rights"])
        calls.add(tool, {"object": name, "section": section, "limit": calls.random.choice([1, 7, 50, 200]),
                         "offset": calls.random.choice([0, 0, 5, 40, 300])})
        calls.add(tool, {"object": calls.random.choice(calls.spellings(name)),
                         "limit": calls.random.choice([1, 20, 200]),
                         "max_response_bytes": calls.random.choice([800, 4000, 20000])})
    calls.odd(tool, {"object": names[0]}, ["object", "section", "limit", "offset", "max_response_bytes"])


def term_calls(calls):
    tool = "search_terms"
    words = ["штрихкод", "пользователь", "настройк", "расчет цен", "обмен данными", "ё", "по", "ab", "Учёт",
             "отправить почту sms", "xml", "версия конфигурации", "а б в", "не по", "нет такого слова"]
    for text in calls.pick("SELECT terms FROM procedure_enrichment ORDER BY id", 120):
        parts = text.replace(",", " ").split()
        words.append(" ".join(calls.random.sample(parts, min(calls.random.choice([1, 2, 3]), len(parts)))))
    for word in words:
        calls.add(tool, {"query": word})
        calls.add(tool, {"query": word, "limit": calls.random.choice([1, 3, 200])})
    clean = [word for word in " ".join(words).split() if word.isalpha() and len(word) > 3]
    for _ in range(150):
        a, b, c = (calls.random.choice(clean) for _ in range(3))
        form = calls.random.choice([
            "{a} AND {b}", "{a} OR {b}", "{a} NOT {b}", "{a}*", "\"{a}\"", "({a} OR {b}) AND {c}",
            "{a} OR {b} AND {c}", "{a} NOT {b} NOT {c}", "\"{a} {b}\"", "{a} {b}*", "NEAR({a} {b})",
            "NEAR({a} {b}, 40)", "NEAR(\"{a}\" {b} {c}, 100)", "^{a}*", "\"{a}\" + \"{b}\"", "terms : {a}*",
            "- terms : {a}*", "{{terms}} : ({a} OR {b})", "{a} OR (по AND {b})", "{a} AND (по OR {b})",
            "\"по\" {a} \"{b}\"", "{a} NOT (по)", "({a}) OR ({b} NOT {c})", "{a} OR - terms : {b}"])
        calls.add(tool, {"query": form.format(a=a, b=b, c=c), "limit": 200})
    for query in ["a-b", "a:b", "по, не", "(", ")", "()", "\"", "\"\"", "\"\"\"\"", "AND", " AND ", "x AND y", "a AND",
                  "NOT a", "a NOT", "данные NOT", "NEAR(", "NEAR()", "NEAR(данные)", "NEAR(данные, x)",
                  "NEAR(данные,)", "near(данные)", "\"NEAR\"(данные)", "данные(почта)", "*", "*reads", "*id", "*x",
                  "* reads", "данные **", "^данные", "^^данные*", "данные + ", "(данные", "данные)", "{terms}:",
                  "{terms} данные*", "{}: данные*", "нет : данные*", "TERMS : данные*", "terms : terms : данные*",
                  "данные* terms:(почта)", "данные* terms:почта", "данные* + почта", "a'b", "a;b (", "данные\n*",
                  "(" * 90 + "данные" + ")" * 90, "(" * 200 + "данные" + ")" * 200,
                  "данные" + " NOT нет" * 250, "данные" + " NOT нет" * 300, "данные" + " OR почта" * 400]:
        calls.add(tool, {"query": query})
    calls.odd(tool, {"query": "данные"}, ["query", "limit"])


def structure_calls(calls):
    tool = "query_call_sites"
    callees = calls.pick("SELECT DISTINCT callee FROM calls ORDER BY 1", 80)
    callees += [row[0] for row in calls.rows("SELECT callee FROM calls GROUP BY 1 ORDER BY count(*) DESC, 1 LIMIT 20")]
    flags = [{}, {"in_loop": True}, {"in_loop": False}, {"in_exception": True}, {"min_depth": 2}, {"limit": 3},
             {"limit": 500}, {"in_loop": True, "in_exception": True}]
    for callee in callees:
        calls.add(tool, {"callee": callee, **calls.random.choice(flags)})
        calls.add(tool, {"callee": callee.split(".")[-1], **calls.random.choice(flags)})
    functions = calls.pick("SELECT f.path, n.name, n.line_start, n.line_end FROM functions n "
                           "JOIN files f ON f.id=n.file_id ORDER BY n.id", 250)
    for path, name, _, _ in functions[:120]:
        calls.add(tool, {"caller": name, **calls.random.choice(flags)})
        calls.add(tool, {"path": path, "limit": 500, **calls.random.choice(flags)})
        calls.add(tool, {"path": path, "caller": name})
    calls.odd(tool, {"callee": callees[0]}, ["callee", "caller", "path", "in_loop", "in_exception", "min_depth", "limit"])
    longest = calls.rows("SELECT f.path, n.name, n.line_start, n.line_end FROM functions n JOIN files f ON f.id=n.file_id "
                         "ORDER BY n.line_end - n.line_start DESC, n.id LIMIT 60")
    for path, name, start, end in functions + longest:
        calls.add("get_node_structure", {"name": name, "path": path,
                                         "max_depth": calls.random.choice([1, 3, 10]), "limit": 500})
        calls.add("get_node_structure", {"name": name})
        for line in {start, end, calls.random.randint(start, end), calls.random.randint(start, end)}:
            calls.add("get_line_context", {"path": path, "line": line})
    path, name, start, _ = functions[0]
    calls.odd("get_node_structure", {"name": name, "path": path}, ["name", "path", "max_depth", "limit"])
    calls.odd("get_line_context", {"path": path, "line": start}, ["path", "line"])
    for other in ["Configuration.xml", "нет.bsl"]:
        calls.add("get_line_context", {"path": other, "line": 2})


def posting_calls(calls):
    tool = "posting_map"
    documents = [row[0] for row in calls.rows("SELECT full_name FROM metadata_objects WHERE meta_type='Document' ORDER BY 1")]
    for name in documents:
        for spelled in calls.spellings(name):
            calls.add(tool, {"object": spelled})
        for depth in [1, 2, 4, 6]:
            calls.add(tool, {"object": name, "depth": depth})
        calls.add(tool, {"object": name, "include_manager_module": False})
        calls.add(tool, {"object": name, "include_manager_module": True, "depth": 5})
        for limit in [1, 3, 200]:
            calls.add(tool, {"object": name, "limit": limit, "writes_offset": calls.random.choice([0, 1, 2, 50])})
        for budget in [800, 3000, 9000]:
            calls.add(tool, {"object": name, "max_response_bytes": budget})
    for name in calls.objects(3):
        calls.add(tool, {"object": name})
    calls.odd(tool, {"object": documents[0]}, ["object", "depth", "limit", "include_manager_module",
                                               "writes_offset", "max_response_bytes"])


def binding_calls(calls):
    functions = calls.pick("SELECT f.path, n.name FROM functions n JOIN files f ON f.id=n.file_id ORDER BY n.id", 250)
    handlers = calls.pick("SELECT DISTINCT callee_proc_name FROM proc_call_graph WHERE call_type IN "
                          "('form_event','subscription','extension_override') ORDER BY 1", 120)
    special = calls.pick(
        "SELECT f.path, n.name FROM functions n JOIN files f ON f.id=n.file_id WHERE f.path LIKE '%HTTPServices%' "
        "OR f.path LIKE '%WebServices%' OR f.path LIKE '%ObjectModule%' OR f.path LIKE '%ManagerModule%' "
        "OR f.path LIKE '%Commands%' OR f.path LIKE '%CommonForms%' OR n.override_target IS NOT NULL ORDER BY n.id", 250)
    jobs = calls.pick("SELECT f.path, n.name FROM functions n JOIN files f ON f.id=n.file_id WHERE n.name IN "
                      "(SELECT DISTINCT callee_proc_name FROM proc_call_graph WHERE call_type NOT IN ('direct')) "
                      "ORDER BY n.id", 200)
    exported = calls.pick("SELECT path, name FROM exported_procs ORDER BY rowid", 200)
    everything = functions + special + jobs + exported
    for name in handlers + [row[1] for row in everything] + ["НетТакой", "", "При%", "ПриСозданииНаСервере"]:
        calls.add("fn:declarative_callers", [name])
        calls.add("fn:indirect_call_hint", [name])
        calls.add("fn:qualified_callers", [name])
    for path, name in everything + [("нет.bsl", "НетТакой")]:
        for kind in ["function_overrides", "indexed_entry_points", "callers_of_definition", "bindings_of_definition",
                     "bound_callees"]:
            calls.add("fn:" + kind, [path, name] if kind in ("bound_callees", "indexed_entry_points") else [name, path])
    for path, name in exported + functions[:100]:
        calls.add("fn:resolved_callers", [name, ""])
        calls.add("fn:resolved_callers", [name, "CommonModules"])


# Этими вызовами пользуется и `../ci_bsl/compare.py`.
GROUPS = [object_calls, form_calls, subscription_calls, link_calls, path_calls, role_calls, schema_calls,
          reference_calls, term_calls, structure_calls, posting_calls, binding_calls]


def without_volatile(value):
    """Время файла на диске и время индексации к содержанию ответа не относятся."""
    if isinstance(value, dict):
        return {k: without_volatile(v) for k, v in value.items() if k not in ("indexed_at", "mtime")}
    if isinstance(value, list):
        return [without_volatile(item) for item in value]
    return value


def same_in_other_order(kind, ours, theirs):
    """Эти вызовы оригинал отдаёт в порядке обхода диска при индексации, порт — по путям."""
    if kind != "fn:qualified_callers":
        return False
    ours, theirs = (sorted(json.dumps(x, sort_keys=True) for x in rows) for rows in (ours, theirs))
    return ours == theirs


def place(ours, theirs):
    a, b = (json.dumps(x, ensure_ascii=False, sort_keys=True) for x in (ours, theirs))
    at = next((i for i, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))
    return f"    порт:     …{a[max(0, at - 100):at + 250]}\n    оригинал: …{b[max(0, at - 100):at + 250]}"


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("original")
    parser.add_argument("port")
    parser.add_argument("work")
    parser.add_argument("roots", nargs="+")
    parser.add_argument("--kind", default="")
    parser.add_argument("--show", type=int, default=5)
    parser.add_argument("--calls", default="")
    options = parser.parse_args()
    totals = collections.defaultdict(lambda: [0, 0, 0])
    slow = collections.Counter()
    slow_original = collections.Counter()
    for root in options.roots:
        conn = sqlite3.connect(f"file:{root}/.code-index/index.db?mode=ro", uri=True)
        calls = Calls(conn, os.path.basename(root))
        if options.calls:
            with open(options.calls) as file:
                calls.out = [json.loads(line) for line in file]
        for group in [] if options.calls else GROUPS:
            try:
                group(calls)
            except IndexError:
                print(f"{group.__name__}: в {root} нет данных", file=sys.stderr)
        seen, unique = set(), []
        for call in calls.out:
            line = json.dumps(call, ensure_ascii=False, sort_keys=True)
            wanted = any(part in call["kind"] for part in options.kind.split(","))
            if wanted and line not in seen:
                seen.add(line)
                unique.append(call)
        queries = os.path.join(options.work, "calls.jsonl")
        with open(queries, "w") as file:
            file.writelines(json.dumps(call, ensure_ascii=False) + "\n" for call in unique)
        with open(queries) as file:
            theirs = subprocess.run([options.original, "run", root], stdin=file, capture_output=True, check=True)
        dump = subprocess.Popen([options.original, "dump", root], stdout=subprocess.PIPE)
        ours = subprocess.run([options.port, root, queries], stdin=dump.stdout, capture_output=True)
        dump.wait()
        ours, theirs = (run.stdout.decode().splitlines() for run in (ours, theirs))
        if len(ours) != len(unique):
            print(f"порт остановился на вызове {json.dumps(unique[len(ours)], ensure_ascii=False)}")
        shown = collections.Counter()
        for call, a, b in zip(unique, ours, theirs):
            kind = call["kind"]
            a, b = json.loads(a), json.loads(b)
            slow[kind] = max(slow[kind], a["ms"])
            slow_original[kind] = max(slow_original[kind], b["ms"])
            totals[kind][0] += 1
            a, b = without_volatile(a["out"]), without_volatile(b["out"])
            if json.dumps(a) == json.dumps(b):
                continue
            if same_in_other_order(kind, a, b):
                totals[kind][2] += 1
            else:
                totals[kind][1] += 1
                shown[kind] += 1
                if shown[kind] <= options.show:
                    print(f"{os.path.basename(root)} {json.dumps(call, ensure_ascii=False)[:400]}\n{place(a, b)}")
    for kind, (count, wrong, moved) in sorted(totals.items()):
        other_order = f", в другом порядке {moved}" if moved else ""
        print(f"{kind}: сравнений {count}, расхождений {wrong}{other_order}, "
              f"самый долгий вызов {slow[kind]} мс (оригинал {slow_original[kind]} мс)")


main()
