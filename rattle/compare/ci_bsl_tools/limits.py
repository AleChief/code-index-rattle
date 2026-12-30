#!/usr/bin/env python3
"""Конфигурация, на которой инструменты упираются в пределы: сотни регистров у документа,
десятки тысяч связей и рёбер, тысячи прав, подписок и обращений.

    python3 -I limits.py BSL_INDEXER НОВАЯ_ПАПКА
    python3 -I compare.py ОРИГИНАЛ ПОРТ ПАПКА НОВАЯ_ПАПКА --calls НОВАЯ_ПАПКА/calls.jsonl

Модули — настоящие файлы, их индексирует оригинал; остальное дописывается в его таблицы.
"""
import json
import os
import sqlite3
import subprocess
import sys

MODULES = 260
CHANGES = 21_000
HUB = "Catalog.Узел"


def module(number):
    lines = ["Процедура Движение() Экспорт"]
    for turn in range(number % 4 + 1):
        lines += ["\tДля Н = 1 По 10 Цикл", "\t\tОбщая.Метод(Н);", "\t\tПопытка", "\t\t\tОбщая.Метод();",
                  "\t\tИсключение", "\t\t\tОбщая.Метод(1, 2);", "\t\tКонецПопытки;", "\tКонецЦикла;"]
        lines.append(f"\tДвижения.Р{number * 2 + turn}.Добавить();")
    lines.append(f"\tДвижения.Р{number + 300}.Записывать = Истина;")
    if number % 5 == 0:
        lines.append("\tДвижения.Записать();")
    lines += ["КонецПроцедуры", "", "Процедура Рядом()", f"\tДвижения.Р{number + 400}.Добавить();", "КонецПроцедуры"]
    return "\n".join(lines) + "\n"


def write(root, path, text):
    full = os.path.join(root, path)
    os.makedirs(os.path.dirname(full), exist_ok=True)
    with open(full, "w") as file:
        file.write(text)


def fill(conn, paths):
    def many(sql, rows):
        conn.executemany(sql, rows)

    objects = [("Document", "Большой"), ("Document", "Длинный"), ("Document", "БезОбработчика"),
               ("Catalog", "Узел"), ("AccumulationRegister", "Общий")]
    objects += [("AccumulationRegister", f"Р{n}") for n in range(700)]
    objects += [("Catalog", f"Х{n}") for n in range(300)]
    many("INSERT OR IGNORE INTO metadata_objects (repo, full_name, meta_type, name, synonym, attributes_json, "
         "full_name_key) VALUES ('default', ?, ?, ?, ?, ?, ?)",
         [(f"{kind}.{name}", kind, name, f"Синоним {name}", json.dumps(
             {"attributes": [{"name": f"Реквизит{k}", "type": "Строка"} for k in range(len(name) * 9)]},
             ensure_ascii=False), f"{kind}.{name}".lower()) for kind, name in objects])

    link = ("INSERT OR IGNORE INTO data_links (repo, from_object, from_path, to_object, link_kind, is_composite, "
            "is_universal, to_object_key) VALUES ('default', ?, ?, ?, ?, ?, ?, ?)")
    links = [("Document.Большой", "", f"AccumulationRegister.Р{n}", "recorder", 0, 0) for n in range(600)]
    links += [("Document.Длинный", "", f"AccumulationRegister.Р{n}", "recorder", 0, 0) for n in range(3)]
    links += [("Document.БезОбработчика", "", f"AccumulationRegister.Р{n}", "recorder", 0, 0) for n in range(50)]
    links += [(f"Document.Д{n}", "", "AccumulationRegister.Общий", "recorder", 0, 0) for n in range(620)]
    links += [(f"Document.Д{n}", "Ссылка", HUB, "attr", n % 2, 0) for n in range(12_000)]
    links += [(f"Document.Д{n}", "Строки.Ссылка", HUB + ".Элемент", "tabular_attr", 0, 0) for n in range(1500)]
    links += [(HUB, f"Поле{n}", f"Catalog.Х{n % 300}", "attr", 0, 0) for n in range(900)]
    links += [(f"Catalog.Х{n}", f"Поле{k}", f"Catalog.У{n}x{k}", "attr", 0, n % 97 == 0) for n in range(300) for k in range(80)]
    many(link, [row + (row[2].lower(),) for row in links])

    keys = {path: name for path, name in paths}
    entry = "Documents/Большой/Ext/ObjectModule.bsl::ОбработкаПроведения"
    long_entry = "Documents/Длинный/Ext/ObjectModule.bsl::ОбработкаПроведения"
    edges = [(entry, f"{name}.Движение", f"{path}::Движение") for path, name in paths if name]
    edges += [("graph.bsl::Корень", f"Ветвь{n}", f"graph.bsl::Ветвь{n}") for n in range(200)]
    edges += [(f"graph.bsl::Ветвь{n}", f"Лист{n}x{k}", f"graph.bsl::Лист{n}x{k}") for n in range(200) for k in range(230)]
    edges += [("graph.bsl::Лист7x7", "Дно", "graph.bsl::Дно"), ("graph.bsl::Лист199x229", "БезАдреса", None)]
    edges += [("mid.bsl::Старт", f"Шаг{n}", f"mid.bsl::Шаг{n}") for n in range(3)]
    edges += [(f"mid.bsl::Шаг{n}", "Цель", "mid.bsl::Цель") for n in range(3)]
    many("INSERT OR IGNORE INTO proc_call_graph (repo, caller_proc_key, callee_proc_name, callee_proc_key, call_type) "
         "VALUES ('default', ?, ?, ?, 'direct')", edges)

    long_id = conn.execute("SELECT id FROM files WHERE path=?", (long_entry.split("::")[0],)).fetchone()[0]
    many("INSERT INTO calls (file_id, caller, callee, line) VALUES (?, 'ОбработкаПроведения', ?, ?)",
         [(long_id, f"Движения.Р{n % 3}.{'Добавить' if n % 2 else 'Записать'}", n // 2 + 2) for n in range(CHANGES)])

    kinds = ["manager", "ref_type", "query_table", "metadata_path"]
    code = [path for path in keys]
    many("INSERT INTO metadata_code_usages (repo, object_ref, object_ref_key, member_path, usage_kind, file_path, line) "
         "VALUES ('default', ?, ?, ?, ?, ?, ?)",
         [(HUB, HUB.lower(), None if n % 3 else "Реквизит", kinds[n % 4], code[n % 90], n // 270 + 1) for n in range(6500)]
         + [(f"AccumulationRegister.Р{n}", f"accumulationregister.р{n}", None, "manager", code[n % len(code)], n + 1)
            for n in range(560)])

    rights = ["Read", "Update", "View", "Insert"]
    rows = [("Большая", f"Catalog.О{n // 4}", rights[n % 4]) for n in range(6000)]
    rows += [(f"Роль{n // 4:04}", HUB, rights[n % 4]) for n in range(5000)]
    rows += [(f"Роль{n:04}", f"{HUB}.Attribute.Код", "View") for n in range(0, 900, 7)]
    many("INSERT OR IGNORE INTO role_rights (repo, role_name, object_name, right_name, object_name_key) "
         "VALUES ('default', ?, ?, ?, ?)", [row + (row[1].lower(),) for row in rows])
    details = [row + (1,) for row in rows]
    details += [(f"Роль{n:04}", HUB, "Delete", 0) for n in range(0, 1250, 3)]
    details += [("Большая", f"Catalog.О{n}", "Delete", 0) for n in range(0, 1500, 11)]
    many("INSERT OR IGNORE INTO role_rights_details (repo, role_name, object_name, object_name_key, right_name, granted) "
         "VALUES ('default', ?, ?, ?, ?, ?)", [(a, b, b.lower(), c, d) for a, b, c, d in details])
    many("INSERT OR IGNORE INTO role_rights_flags VALUES ('default', ?, ?, ?, ?)",
         [("Большая", 1, 1, 0)] + [(f"Роль{n:04}", n % 5 == 0, n % 2, n % 3 == 0) for n in range(1250)])

    many("INSERT OR IGNORE INTO event_subscriptions (repo, name, event, handler_module, handler_proc, sources_json, "
         "source_path) VALUES ('default', ?, ?, 'Общая', ?, ?, ?)",
         [(f"Подписка{n:04}", ["ПриЗаписи", "ПередЗаписью", "ОбработкаПроведения"][n % 3], f"Обработчик{n}",
           json.dumps([f"cfg:CatalogRef.Х{(n + k) % 300}" for k in range(n % 40)] + ["cfg:DocumentObject.Большой"] * (n % 2)),
           f"EventSubscriptions/Подписка{n:04}.xml") for n in range(2600)])
    for name in ["Большой", "Длинный"]:
        many("INSERT OR IGNORE INTO metadata_modules (repo, full_name, object_name, module_type, object_id, property_id, "
             "code_path, extension_name) VALUES ('default', ?, ?, 'ObjectModule', 'о', 'с', ?, '')",
             [(f"Documents.{name}.ObjectModule", f"Documents.{name}", f"Documents/{name}/Ext/ObjectModule.bsl")])
    conn.commit()


def calls():
    out = []

    def add(kind, **args):
        out.append({"kind": kind, "args": args})

    budgets = [None, 1000, 5000, 20_000, 100_000, 10_000_000]
    for document in ["Большой", "Длинный", "БезОбработчика"]:
        name = "Document." + document
        for budget in budgets:
            size = {} if budget is None else {"max_response_bytes": budget}
            add("posting_map", object=name, **size)
            add("posting_map", object=name, depth=1, include_manager_module=True, **size)
            for offset in [0, 1, 150, 200, 399, 400, 10_000]:
                add("posting_map", object=name, writes_offset=offset, **size)
                add("posting_map", object=name, writes_offset=offset, limit=17, **size)
    for name in [HUB, "Catalog.Х1", "Catalog.Х97", "Document.Большой", "AccumulationRegister.Общий", HUB + ".Элемент"]:
        for direction in ["out", "in", "both"]:
            for depth in [1, 2, 3, 5]:
                for limit, offset in [(100, 0), (1000, 0), (1000, 19_500), (1000, 25_000), (7, 899), (1, 0)]:
                    add("get_data_links", object=name, direction=direction, depth=depth, limit=limit, offset=offset,
                        max_response_bytes=400_000)
                add("get_data_links", object=name, direction=direction, depth=depth, limit=1000)
    for source, target in [("Document.Д5", "Catalog.У7x7"), ("Document.Д5", "Catalog.Нет"), (HUB, "Catalog.У299x79"),
                           ("Catalog.У7x7", "Document.Д5"), ("Document.Д11999", "Catalog.Х0"), (HUB, HUB)]:
        for depth in [1, 2, 3, 6, 10]:
            add("find_data_path", **{"from": source, "to": target, "max_depth": depth})
            add("find_data_path", **{"from": source, "to": target, "max_depth": depth, "through_defined_types": True})
    for source, target in [("graph.bsl::Корень", "Дно"), ("Корень", "Дно"), ("Корень", "БезАдреса"), ("Корень", "Нет"),
                           ("Старт", "Цель"), ("mid.bsl::Старт", "mid.bsl::Цель"), ("Ветвь7", "Дно")]:
        for depth in [1, 2, 3, 4, 5]:
            add("find_path_bsl", **{"from": source, "to": target, "max_depth": depth})
    for name in [HUB, HUB + ".Элемент", "AccumulationRegister.Р1", "Catalog.Х5"]:
        for budget in budgets:
            size = {} if budget is None else {"max_response_bytes": budget}
            add("find_references", object=name, **size)
            for section in ["data_refs", "code_usages", "role_rights"]:
                for offset in [0, 199, 200, 1999, 2000, 2001, 4990, 13_400, 50_000]:
                    add("find_references", object=name, section=section, offset=offset, limit=200, **size)
    for args in [{"role": "Большая"}, {"object": HUB}, {"object": HUB, "role": "Роль0007"}, {"role": "Роль0005"},
                 {"object": HUB + ".Attribute.Код"}, {"object": "Catalog.О5"}]:
        add("get_role_rights", **args)
        for limit in [1, 50, 99, 100]:
            for offset in [0, 1, 99, 1000, 1240, 1249, 1450, 1499, 5000]:
                add("get_role_rights", **args, limit=limit, offset=offset)
    add("get_register_writers", object="AccumulationRegister.Общий")
    add("get_register_writers", object="AccumulationRegister.Р1")
    for limit in [1, 50, 1999, 2000, 2001]:
        for offset in [0, 1, 600, 2599, 2600]:
            for budget in budgets:
                size = {} if budget is None else {"max_response_bytes": budget}
                add("get_event_subscriptions", limit=limit, offset=offset, **size)
            add("get_event_subscriptions", limit=limit, offset=offset, source="Catalog.Х7")
            add("get_event_subscriptions", limit=limit, offset=offset, source="Document.Большой", event="ПриЗаписи")
    for flags in [{}, {"in_loop": True}, {"in_exception": True}, {"min_depth": 3}]:
        for limit in [1, 50, 499, 500, 501]:
            add("query_call_sites", callee="Общая.Метод", limit=limit, **flags)
            add("query_call_sites", callee="Метод", limit=limit, **flags)
    for text in ["Р", "%", "Син", "Х1", "_", "Реквизит"]:
        for budget in budgets:
            size = {} if budget is None else {"max_response_bytes": budget}
            add("get_object_structure", name_like=text, **size)
            add("get_object_structure", name_like=text, names_only=True, meta_type="Справочник", **size)
    for name in ["Движение", "Рядом", "Корень"]:
        for kind in ["declarative_callers", "qualified_callers", "indirect_call_hint"]:
            out.append({"kind": "fn:" + kind, "args": [name]})
        out.append({"kind": "fn:resolved_callers", "args": [name, ""]})
    return out


def main():
    indexer, root = sys.argv[1:3]
    os.makedirs(root)
    write(root, "Configuration.xml", "<MetaDataObject/>\n")
    for name in ["Большой", "Длинный"]:
        write(root, f"Documents/{name}/Ext/ObjectModule.bsl", "Процедура ОбработкаПроведения()\n\tА = 1;\nКонецПроцедуры\n")
    for number in range(MODULES):
        write(root, f"CommonModules/М{number:03}/Ext/Module.bsl", module(number))
    subprocess.run([indexer, "index", root], check=True, stdout=subprocess.DEVNULL)
    conn = sqlite3.connect(os.path.join(root, ".code-index/index.db"))
    paths = [(path, path.split("/")[1] if path.startswith("CommonModules/") else "")
             for (path,) in conn.execute("SELECT path FROM files WHERE language='bsl' ORDER BY path")]
    fill(conn, paths)
    conn.close()
    with open(os.path.join(root, "calls.jsonl"), "w") as file:
        file.writelines(json.dumps(call, ensure_ascii=False) + "\n" for call in calls())


main()
