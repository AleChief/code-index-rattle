"""Ошибки оригинала, найденные после выпуска 1.29.0: #233-#241 исправлены в 1.29.1, #247-#251 - в 1.30.0.

Свой стенд из двух репозиториев: остальные проверки считают файлы и функции эталонов, и новые файлы сдвинули бы счёт.
Верный ответ виден из самих файлов ниже, поэтому проверка одинакова для оригинала и для порта.
"""

from __future__ import annotations

import sqlite3
from pathlib import Path
from typing import Any, Callable

from . import dbdump
from . import fixtures as f
from .lab import Answer, Lab
from .server import McpClient, Stand
from .stands import settle

CODE = {
    "ok.py": "def survivor():\n    return 1\n",
    "r/lib.rs": "use std::{fs, io::{self, Read as R}};\nuse serde::*;\nuse anyhow::Result as Res;\nextern crate alloc;\n\nunion BitsRs {\n    a: u32,\n    b: f32,\n}\n",
    "c/rec.c": "typedef struct {\n    int x;\n} PointC;\n\ntypedef union {\n    int i;\n    float f;\n} VarC;\n\ntypedef enum { RED_C, BLUE_C } ColorC;\n\n"
               "struct OuterC {\n    struct InnerC {\n        int z;\n    } in;\n};\n",
    "c/rec.cpp": "typedef struct {\n    int x;\n    int twiceCpp() { return dblCpp(x); }\n} BoxCpp;\n\nusing AliasCpp = struct {\n    int m() { return 1; }\n};\n",
    "go/rec.go": "package rec\n\nimport `os/exec`\n\ntype ConfGo = struct {\n\tA int\n}\n\nfunc runGo() { exec.Command(\"ls\") }\n",
    "php/use.php": "<?php\nuse FooPhp\\{Bar, Baz as Q};\nuse A\\B, C\\D as E;\n",
    "js/re.js": "export { a } from \"./re-export-js\";\nexport * from \"star-js\";\nasync function lazyJs() {\n  return import(\"lazy-js\");\n}\n",
    "ts/re.ts": "export { b } from \"./re-export-ts\";\nimport fsTs = require(\"fs-ts\");\n",
    "py/fut.py": "from __future__ import annotations\n",
    "py/body.py": "def both_criteria():\n    needle = 1\n    other = 2\n    return needle\n\n\ndef only_other():\n    other = 3\n    return other\n",
    "java/Mark.java": "/** Метка. */\npublic @interface MarkJava {\n    int LIMIT_JAVA = 5;\n    String valueJava() default \"x\";\n}\n\ninterface ConfigJava {\n    int MAX_JAVA = limitJava(), MIN_JAVA = 1;\n    void runJava();\n}\n",
    "java/Init.java": "class InitJava {\n    int size = loadJava(), rest = otherJava(1);\n    static final Runnable TASK_JAVA = () -> taskJava();\n    static int loadJava() { return 1; }\n    static int otherJava(int a) { return a; }\n    static void taskJava() { }\n}\n",
    "cs/Init.cs": "class InitCs {\n    int size = LoadCs();\n    static readonly System.Action TaskCs = () => RunCs();\n    static int LoadCs() { return 1; }\n    static void RunCs() { }\n}\n",
    "rb/acc.rb": "class AccountRb\n  class << self\n    def make_rb\n      build_rb(1)\n    end\n  end\n\n  def self.build_rb(x)\n    x\n  end\n\n  def run_rb\n  end\nend\n",
}

FORM = "Documents/ЗаказКлиента/Forms/ФормаДокумента/Ext/Form/Module.bsl"
OBJECT = "Documents/ЗаказКлиента/Ext/ObjectModule.bsl"
COMMON = "CommonModules/СвойВызов/Ext/Module.bsl"


def _child(tag: str, name: str, inner: str = "") -> str:
    return (f'<?xml version="1.0" encoding="UTF-8"?>\n<MetaDataObject {f.NS_CFG}>\n<{tag} uuid="{f._uuid(tag + name)}"><Properties><Name>{name}</Name>{f._cfg_syn(name)}{inner}</Properties>'
            f"</{tag}>\n</MetaDataObject>\n")


def cf_files() -> dict[str, str]:
    """Та же конфигурация, что в стенде, и строки, на которых оригинал ошибался."""
    files = f.bsl_cfg_files()
    # Имя процедуры и модуля в вызове записано другим регистром, чем в объявлении.
    files["CommonModules/ДругойРегистр.xml"] = _child("CommonModule", "ДругойРегистр", "<Global>false</Global><Server>true</Server>")
    files["CommonModules/ДругойРегистр/Ext/Module.bsl"] = ("Процедура ВызватьИначе() Экспорт\n    работасзаказами.РАССЧИТАТЬСУММУ(1, 2);\n    Документы.заказклиента.ТЕКСТЗАПРОСАЗАКАЗОВ();\nКонецПроцедуры\n")
    # Обработчик формы и подписки в описании записан не тем регистром, что в модуле.
    form = "Documents/ЗаказКлиента/Forms/ФормаДокумента/Ext/Form.xml"
    files[form] = files[form].replace(">ПриОткрытии<", ">приоткрытии<")
    sub = "EventSubscriptions/ПриЗаписиКонтрагента.xml"
    files[sub] = files[sub].replace("ОбщегоНазначения.ПриЗаписиКонтрагента", "ОбщегоНазначения.призаписиконтрагента")
    # Вызов своего модуля через ЭтотОбъект и ЭтаФорма (#250).
    files[FORM] += "\n&НаСервере\nПроцедура ЗаполнитьСвоё() Экспорт\nКонецПроцедуры\n\n&НаСервере\nПроцедура ПозватьСвоё()\n    ЭтотОбъект.ЗаполнитьСвоё();\nКонецПроцедуры\n\n&НаСервере\nПроцедура ПозватьФорму()\n    ЭтаФорма.ЗаполнитьСвоё();\nКонецПроцедуры\n"
    files[OBJECT] += "\nПроцедура ЗаполнитьСвоё() Экспорт\nКонецПроцедуры\n\nПроцедура ИзОбъекта()\n    ThisObject.ЗаполнитьСвоё();\nКонецПроцедуры\n"
    # Обработчики, имя которых код отдаёт платформе строкой (#251).
    files[FORM] += ('\n&НаКлиенте\nПроцедура СпроситьСвоё()\n    Оповещение = Новый ОписаниеОповещения("ПослеВопроса", ЭтотОбъект);\n    ПодключитьОбработчикОжидания("ПоТаймеру", 5, Истина);\nКонецПроцедуры\n\n'
                    '&НаКлиенте\nПроцедура ПослеВопроса(Ответ, Дополнительно) Экспорт\nКонецПроцедуры\n\n&НаКлиенте\nПроцедура ПоТаймеру()\nКонецПроцедуры\n')
    files["CommonModules/СвойВызов.xml"] = _child("CommonModule", "СвойВызов", "<Global>false</Global><Server>true</Server>")
    files[COMMON] = "Процедура ЗаполнитьСвоё() Экспорт\nКонецПроцедуры\n\nПроцедура ЧужаяФорма(ЭтаФорма)\n    ЭтаФорма.ЗаполнитьСвоё();\nКонецПроцедуры\n"
    files["Subsystems/Продажи.xml"] = _child("Subsystem", "Продажи", '<Content><xr:Item xsi:type="xr:MDObjectRef">Document.ЗаказКлиента</xr:Item></Content>')
    files["DefinedTypes/Контрагент.xml"] = _child("DefinedType", "Контрагент", "<Type><v8:Type>cfg:CatalogRef.Контрагенты</v8:Type></Type>")
    more = "<CommonModule>ДругойРегистр</CommonModule><CommonModule>СвойВызов</CommonModule><Subsystem>Продажи</Subsystem><DefinedType>Контрагент</DefinedType>"
    files["Configuration.xml"] = files["Configuration.xml"].replace("</ChildObjects>", more + "</ChildObjects>")
    return files


def run(lab: Lab, binary: Path, ws: Path) -> None:
    f.write_all(ws / "code", CODE)
    f.write_all(ws / "cf", cf_files())
    st = Stand(binary, ws, [{"alias": "code", "path": ws / "code", "language": "python"}, {"alias": "cf", "path": ws / "cf", "language": "bsl"}])
    try:
        st.start()
        settle(st)
        code(lab, st, ws / "code")
        cf(lab, st, ws / "cf")
    finally:
        st.stop()


def _check(lab: Lab, st: Stand, number: int, slug: str, title: str, tool: str, args: dict[str, Any], ok: Callable[[Answer], Any], expected: str,
           client: McpClient | None = None, param: str | None = None, cause: str = "") -> Answer:
    # Каждый вызов в своей сессии: отсев уже отданных строк не должен влиять на чужую проверку.
    if client is None:
        client = McpClient(st.client.url)
        client.connect()
    a = Answer(tool, args, client.call(tool, args))
    try:
        fine, got = bool(not a.error and ok(a)), a.short()
    except Exception as exc:  # noqa: BLE001 - ответ не той формы
        fine, got = False, f"{type(exc).__name__}: {exc}: {a.short()}"
    lab.add(f"issue.{number}.{slug}", f"#{number}: {title}", fine, tool=tool, param=param, area="answer", sev="major", cause=cause or f"issue-{number}", call=a, expected=expected, actual=got)
    return a


def _db(lab: Lab, number: int, slug: str, title: str, table: str, lang: str, got: Any, want: Any, ok: bool) -> None:
    lab.add(f"issue.{number}.{slug}", f"#{number}: {title}", ok, area="index", sev="major", cause=f"issue-{number}", table=table, lang=lang, expected=str(want), actual=str(got))


def code(lab: Lab, st: Stand, repo: Path) -> None:
    conn, tmp = dbdump.open_copy(repo)
    try:
        def imports(path: str) -> set[tuple]:
            return set(conn.execute("SELECT module, name, alias FROM imports i JOIN files f ON f.id = i.file_id WHERE f.path = ?", (path,)))

        def full(module: str | None, name: str | None, sep: str) -> str:
            return sep.join(x for x in (module, name) if x)

        def classes(path: str) -> dict[str, str]:
            return dict(conn.execute("SELECT name, bases FROM classes c JOIN files f ON f.id = c.file_id WHERE f.path = ?", (path,)))

        def functions(path: str) -> set[str]:
            return {n for n, in conn.execute("SELECT COALESCE(qualified_name, name) FROM functions c JOIN files f ON f.id = c.file_id WHERE f.path = ?", (path,))}

        def calls(path: str) -> set[tuple]:
            return set(conn.execute("SELECT caller, callee FROM calls c JOIN files f ON f.id = c.file_id WHERE f.path = ?", (path,)))

        def variables(path: str) -> set[str]:
            return {n for n, in conn.execute("SELECT name FROM variables c JOIN files f ON f.id = c.file_id WHERE f.path = ?", (path,))}

        for slug, lang, path, mods in (("rust", "rust", "r/lib.rs", ("std::fs", "std::io", "std::io::Read", "serde::*", "anyhow::Result", "alloc")), ("go", "go", "go/rec.go", ("os/exec",)),
                                       ("php", "php", "php/use.php", ("FooPhp\\Bar", "FooPhp\\Baz", "A\\B", "C\\D")), ("js", "javascript", "js/re.js", ("./re-export-js", "star-js", "lazy-js")),
                                       ("ts", "typescript", "ts/re.ts", ("./re-export-ts", "fs-ts")), ("python", "python", "py/fut.py", ("__future__",))):
            rows = imports(path)
            # Путь импорта разложен на модуль и последнее имя: `std::io::Read` лежит как (std::io, Read), `os/exec` как (os, exec).
            have = {m for m, _n, _a in rows} | {full(m, n, sep) for m, n, _a in rows for sep in ("::", "/")}
            _db(lab, 237, f"imports.{slug}", f"импорты {lang} записаны по одному и с именем модуля", "imports", lang, sorted(rows, key=str), f"модули {mods}", set(mods) <= have)
        rows = imports("r/lib.rs")
        _db(lab, 237, "alias.rust", "псевдоним as в Rust записан при своём импорте", "imports", "rust", sorted(rows, key=str), "anyhow::Result с псевдонимом Res, std::io::Read с псевдонимом R",
            {("anyhow::Result", "Res"), ("std::io::Read", "R")} <= {(full(m, n, "::"), a) for m, n, a in rows})
        for slug, lang, path, names in (("rust.union", "rust", "r/lib.rs", {"BitsRs"}), ("c", "c", "c/rec.c", {"PointC", "VarC", "ColorC", "OuterC", "InnerC"}), ("cpp", "cpp", "c/rec.cpp", {"BoxCpp", "AliasCpp"}),
                                        ("go", "go", "go/rec.go", {"ConfGo"})):
            _db(lab, 238, f"types.{slug}", f"тип с именем только снаружи записи находится ({lang})", "classes", lang, sorted(classes(path)), sorted(names), names <= set(classes(path)))
        _db(lab, 238, "methods.cpp", "метод структуры без имени не теряется", "functions", "cpp", sorted(functions("c/rec.cpp")), "BoxCpp::twiceCpp и AliasCpp::m", {"BoxCpp::twiceCpp", "AliasCpp::m"} <= functions("c/rec.cpp"))
        got = classes("java/Mark.java")
        _db(lab, 247, "annotation", "@interface попадает в типы", "classes", "java", got, "MarkJava с пометкой @interface", got.get("MarkJava") == "@interface")
        _db(lab, 247, "element", "элемент @interface попадает в функции", "functions", "java", sorted(functions("java/Mark.java")), "MarkJava.valueJava", "MarkJava.valueJava" in functions("java/Mark.java"))
        want = {"LIMIT_JAVA", "MAX_JAVA", "MIN_JAVA"}
        _db(lab, 247, "constants", "константы интерфейса попадают в переменные", "variables", "java", sorted(variables("java/Mark.java")), sorted(want), want <= variables("java/Mark.java"))
        _db(lab, 247, "constant.call", "вызов в значении константы попадает в граф", "calls", "java", sorted(calls("java/Mark.java")), "limitJava", any(b == "limitJava" for _a, b in calls("java/Mark.java")))
        for lang, path, names in (("java", "java/Init.java", {"loadJava", "otherJava", "taskJava"}), ("csharp", "cs/Init.cs", {"LoadCs", "RunCs"})):
            have = {b for _a, b in calls(path)}
            _db(lab, 248, f"calls.{lang}", f"вызовы из инициализатора поля попадают в граф ({lang})", "calls", lang, sorted(calls(path)), sorted(names), names <= have)
        _db(lab, 249, "class", "class << self не записан как класс self", "classes", "ruby", sorted(classes("rb/acc.rb")), "только AccountRb", set(classes("rb/acc.rb")) == {"AccountRb"})
        _db(lab, 249, "method", "метод из class << self принадлежит внешнему классу", "functions", "ruby", sorted(functions("rb/acc.rb")), "AccountRb.make_rb рядом с AccountRb.build_rb",
            {"AccountRb.make_rb", "AccountRb.build_rb", "AccountRb#run_rb"} == functions("rb/acc.rb"))
    finally:
        dbdump.close_copy(conn, tmp)
    r = {"repo": "code"}
    _check(lab, st, 237, "tool.group", "get_imports находит модуль из группы use", "get_imports", {**r, "module": "std::io"}, lambda a: any(x.get("module") == "std::io" for x in a.rows), "строка с module = std::io")
    _check(lab, st, 238, "tool.class", "get_class находит тип из typedef struct", "get_class", {**r, "name": "PointC"}, lambda a: "} PointC;" in a.text, "тело с «} PointC;»")
    _check(lab, st, 238, "tool.symbol", "find_symbol находит тип из typedef struct", "find_symbol", {**r, "name": "PointC"}, lambda a: "c/rec.c" in a.text, "класс PointC в c/rec.c")
    both = {**r, "pattern": "needle", "regex": "other"}
    _check(lab, st, 239, "lines", "grep_body с pattern и regex называет строки pattern", "grep_body", both,
           lambda a: "both_criteria" in a.text and "only_other" not in a.text and 'both_criteria (function) L1-4: 2,4"' in a.text, "both_criteria со строками совпадений pattern: 2 и 4", param="pattern")
    _check(lab, st, 239, "conflict", "grep_body называет неприменённый критерий", "grep_body", both, lambda a: "search_param_conflict" in a.text, "search_param_conflict в ответе", param="regex")
    _check(lab, st, 239, "blank", "пустой критерий уступает заполненному", "grep_body", {**r, "pattern": "", "regex": "need.e"}, lambda a: "both_criteria" in a.text and "only_other" not in a.text, "находка по regex", param="pattern")
    _check(lab, st, 248, "tool.callers", "get_callers видит вызов из инициализатора поля", "get_callers", {**r, "function_name": "LoadCs"}, lambda a: "cs/Init.cs" in a.text and a.rows, "вызов из cs/Init.cs")
    _check(lab, st, 249, "tool.class", "find_symbol не знает класса self", "find_symbol", {**r, "name": "self"}, lambda a: "rb/acc.rb" not in a.text, "класса self в rb/acc.rb нет")


def cf(lab: Lab, st: Stand, repo: Path) -> None:
    r = {"repo": "cf"}
    c = McpClient(st.client.url)
    c.connect()
    count = "SELECT COUNT(*) AS n FROM metadata_objects WHERE name = '{}'"
    for n, (slug, name) in enumerate((("first", "Менеджер"), ("second", "Кладовщик"))):
        _check(lab, st, 233, slug, "отсев сессии не убирает строки другого запроса bsl_sql", "bsl_sql", {**r, "sql": count.format(name)}, lambda a: a.body.get("rows") == [[1]], "rows = [[1]] в обоих ответах", client=c, param="sql")

    def rows(a: Answer, *words: str) -> bool:
        return bool(a.rows) and all(w.lower() in a.text.lower() for w in words)
    _check(lab, st, 234, "sites", "query_call_sites не различает регистр", "query_call_sites", {**r, "callee": "РАБОТАСЗАКАЗАМИ.рассчитатьсумму"}, lambda a: rows(a, "ВызватьИначе", "ОбновитьИтоги"), "вызовы из ВызватьИначе и ОбновитьИтоги", param="callee")
    _check(lab, st, 234, "node", "get_node_structure не различает регистр", "get_node_structure", {**r, "name": "обработатьзаказ"}, lambda a: "ОбработатьЗаказ" in a.text and "did_you_mean" not in a.text, "структура ОбработатьЗаказ", param="name")
    _check(lab, st, 234, "path", "find_path_bsl не различает регистр", "find_path_bsl", {**r, "from": "ОБРАБОТКАПРОВЕДЕНИЯ", "to": "рассчитатьсумму"}, lambda a: rows(a, "ОбработатьЗаказ"), "путь через ОбработатьЗаказ", param="from")
    _check(lab, st, 234, "callers", "get_callers видит вызов, записанный другим регистром", "get_callers", {**r, "function_name": "РассчитатьСумму"}, lambda a: "ВызватьИначе" in a.text, "среди вызывающих есть ВызватьИначе")
    _check(lab, st, 234, "callers.query", "get_callers принимает имя в любом регистре", "get_callers", {**r, "function_name": "рассчитатьсумму"}, lambda a: "ВызватьИначе" in a.text and "ОбновитьИтоги" in a.text, "те же вызывающие", param="function_name")
    _check(lab, st, 234, "tree", "get_call_tree не различает регистр", "get_call_tree", {**r, "root": "ОБРАБОТАТЬЗАКАЗ", "direction": "callees"}, lambda a: "СообщитьПользователю" in a.text, "дерево ОбработатьЗаказ", param="root")
    key = ("SELECT caller_proc_key, callee_proc_name, callee_proc_key, call_type FROM proc_call_graph")
    conn, tmp = dbdump.open_copy(repo)
    try:
        edges = conn.execute(key).fetchall()
        have = {(a.split("::")[-1], (k or "").split("::")[-1], t) for a, _n, k, t in edges}

        def edge(slug: str, title: str, want: set, path: str = "") -> None:
            got = {(a.split("::")[-1], k or "") for a, _n, k, _t in edges}
            fine = all(any(x == a and y.endswith(f"{path}::{b}") for x, y in got) for a, b in want)
            _db(lab, 234 if not path else 250, slug, title, "proc_call_graph", "cfg", sorted(e for e in edges if any(e[0].endswith("::" + a) for a, _b in want)), sorted(want), fine)
        edge("graph.module", "вызов модуля другим регистром получает адрес", {("ВызватьИначе", "РассчитатьСумму")})
        edge("graph.manager", "вызов модуля менеджера другим регистром получает адрес", {("ВызватьИначе", "ТекстЗапросаЗаказов")})
        bound = {(k or "").split("::")[-1]: t for _a, _n, k, t in edges if t != "direct"}
        _db(lab, 234, "graph.handlers", "обработчики формы и подписки получают адрес при другом регистре", "proc_call_graph", "cfg", sorted(have - {h for h in have if h[2] == "direct"}), "ПриОткрытии и ПриЗаписиКонтрагента с адресом",
            {"ПриОткрытии", "ПриЗаписиКонтрагента"} <= set(bound))
        edge("form.this_object", "ЭтотОбъект в форме ведёт в модуль формы", {("ПозватьСвоё", "ЗаполнитьСвоё")}, FORM)
        edge("form.this_form", "ЭтаФорма в форме ведёт в модуль формы", {("ПозватьФорму", "ЗаполнитьСвоё")}, FORM)
        edge("object.this_object", "ThisObject в модуле объекта ведёт в него же", {("ИзОбъекта", "ЗаполнитьСвоё")}, OBJECT)
        alien = [e for e in edges if e[0].endswith("::ЧужаяФорма") and e[2]]
        _db(lab, 250, "foreign.form", "ЭтаФорма вне формы - чужая форма, адреса нет", "proc_call_graph", "cfg", alien, "адреса нет", not alien)
    except sqlite3.Error as exc:
        _db(lab, 234, "graph.module", "граф читается", "proc_call_graph", "cfg", exc, "таблица proc_call_graph", False)
    finally:
        dbdump.close_copy(conn, tmp)
    for slug, name, title in (("callback", "ПослеВопроса", "ОписаниеОповещения"), ("idle", "ПоТаймеру", "ПодключитьОбработчикОжидания")):
        _check(lab, st, 251, f"tool.{slug}", f"get_callers называет, кто назначил обработчик через {title}", "get_callers", {**r, "function_name": name}, lambda a: "СпроситьСвоё" in a.text, "процедура СпроситьСвоё")
    _check(lab, st, 250, "tool.callers", "get_callers показывает вызов через ЭтотОбъект", "get_callers", {**r, "function_name": "ЗаполнитьСвоё", "callee_path_glob": "Documents/**/Form/Module.bsl"},
           lambda a: "ПозватьСвоё" in a.text and "ПозватьФорму" in a.text and "ИзОбъекта" not in a.text, "ПозватьСвоё и ПозватьФорму, без ИзОбъекта")
    for slug, name, canon in (("module", "ОбщийМодуль.РаботаСЗаказами", "CommonModule.РаботаСЗаказами"), ("role", "Роль.Менеджер", "Role.Менеджер"), ("subsystem", "Подсистема.Продажи", "Subsystem.Продажи"),
                              ("defined_type", "ОпределяемыйТип.Контрагент", "DefinedType.Контрагент"), ("subscription", "ПодпискаНаСобытие.ПередЗаписьюЗаказа", "EventSubscription.ПередЗаписьюЗаказа")):
        _check(lab, st, 240, f"structure.{slug}", f"get_object_structure понимает {name.split('.')[0]}", "get_object_structure", {**r, "full_name": name}, lambda a, canon=canon: canon in a.text and "did_you_mean" not in a.text, canon, param="full_name")
        _check(lab, st, 240, f"profile.{slug}", f"get_object_profile понимает {name.split('.')[0]}", "get_object_profile", {**r, "full_name": name}, lambda a, canon=canon: canon in a.text and "did_you_mean" not in a.text, canon, param="full_name")
    _check(lab, st, 240, "references", "find_references понимает ОпределяемыйТип", "find_references", {**r, "object": "ОбщийМодуль.РаботаСЗаказами"}, lambda a: '"found":true' in a.text.replace(" ", ""), "found = true", param="object")
    _check(lab, st, 240, "links", "get_data_links понимает Подсистема", "get_data_links", {**r, "object": "Подсистема.Продажи"}, lambda a: "Document.ЗаказКлиента" in a.text, "связь с Document.ЗаказКлиента", param="object")
    _check(lab, st, 240, "meta_type", "отбор meta_type понимает русское имя вида", "get_object_structure", {**r, "name_like": "Заказ", "meta_type": "ОбщийМодуль"}, lambda a: "CommonModule.РаботаСЗаказами" in a.text and "Document." not in a.text, "CommonModule.РаботаСЗаказами", param="meta_type")
    _check(lab, st, 240, "sql", "bsl_sql понимает русское имя вида в литерале", "bsl_sql", {**r, "sql": "SELECT full_name FROM metadata_objects WHERE full_name = 'ОбщийМодуль.РаботаСЗаказами'"}, lambda a: a.body.get("rows") == [["CommonModule.РаботаСЗаказами"]], "одна строка", param="sql")
    _check(lab, st, 241, "find_path", "find_path не различает регистр имён 1С", "find_path", {**r, "from": "обработкапроведения", "to": "РАССЧИТАТЬСУММУ"}, lambda a: '"found":true' in a.text.replace(" ", ""), "found = true", param="from")
    _check(lab, st, 241, "find_path_bsl", "find_path_bsl не различает регистр ключа", "find_path_bsl", {**r, "from": f"{OBJECT.lower()}::обработкапроведения", "to": "ОБРАБОТАТЬЗАКАЗ"}, lambda a: rows(a, "ОбработатьЗаказ"), "ребро к ОбработатьЗаказ", param="from")
    _check(lab, st, 234, "posting", "posting_map находит обработчик проведения", "posting_map", {**r, "object": "документ.заказклиента"}, lambda a: "ОбработкаПроведения" in a.text, "ОбработкаПроведения", param="object")
