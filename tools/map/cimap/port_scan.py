"""Разбор исходников порта на Rattle: то же, что static_scan, для другого устройства кода.

Описание инструмента лежит в `specs.rs` тройкой (имя, описание, схема), обработчик находится по ветке
`"имя" => …`, а таблицы заменены списками в памяти: обращение к списку `data_links()` соответствует таблице
`data_links` оригинала. Имена таблиц берутся из `ci_sql/src/schema_sql.rs`: их же видит запрос `bsl_sql`.
"""

from __future__ import annotations

import json
import re
import subprocess
from pathlib import Path
from typing import Any

from .static_scan import Func, Project

# Обращение в коде -> таблица оригинала с теми же данными.
READS = {
    "files": r"\bindex\s*\.\s*(?:files|file|find)\b|\.files\b", "functions": r"\b(?:Texts|Names)::Functions\b|\.functions\b|\bindex\s*\.\s*function\(",
    "classes": r"\b(?:Texts|Names)::Classes\b|\.classes\b|\bindex\s*\.\s*class\(", "imports": r"\bNames::(?:Imports|Modules)\b|\.imports\b",
    "calls": r"\bNames::Calle(?:e|r)s\b|\bindex\s*\.\s*calls\(", "variables": r"\bNames::Variables\b|\.variables\b",
    "file_contents": r"\bCategory::Code\b|\bindex\s*\.\s*text\(", "text_contents": r"\bTexts::Files\b|\bCategory::Text\b|\bindex\s*\.\s*text\(",
    "file_parse_issues": r"\bincomplete\b|\bis_incomplete\b", "file_marks": r"\bNotes::of\b|\.marks\b",
    "metadata_objects": r"\.objects\(\)", "config_manifest": r"\.manifest\(\)", "metadata_forms": r"\.forms\(\)", "event_subscriptions": r"\.subscriptions\(\)",
    "subscription_defined_types": r"\.subscription_types\(\)", "proc_call_graph": r"\.call_graph\(\)|\.edges_(?:from|to)\(", "metadata_modules": r"\.modules\(\)",
    "exported_procs": r"\.exported_procs\(\)|\.exports\(", "procedure_enrichment": r"\.terms(?:_reader|_count)?\(\)|\.with_trigram\(", "data_links": r"\.data_links\(\)",
    "direct_edge_files": r"\.sorted_direct_edges\(\)|\.direct_edge_files\(\)", "module_variable_users": r"\.module_variable_users\(\)", "role_rights": r"\.role_rights\(\)",
    "role_rights_flags": r"\.role_flags\(\)", "role_rights_details": r"\.role_details\(\)", "metadata_parse_issues": r"\.parse_issues\(\)",
    "metadata_code_usages": r"\.code_usages\(\)", "dcs_schemas": r"\.dcs_schemas\(\)", "dcs_datasets": r"\.dcs_datasets\(\)",
}
# Поле данных -> таблица, которую оно заполняет: где в него кладут строки.
FIELDS = {
    "functions": "functions", "classes": "classes", "imports": "imports", "calls": "calls", "variables": "variables", "objects": "metadata_objects", "manifest": "config_manifest",
    "forms": "metadata_forms", "subscriptions": "event_subscriptions", "subscription_types": "subscription_defined_types", "call_graph": "proc_call_graph",
    "modules": "metadata_modules", "exported_procs": "exported_procs", "data_links": "data_links", "direct_edge_files": "direct_edge_files",
    "module_variable_users": "module_variable_users", "role_rights": "role_rights", "role_flags": "role_rights_flags", "role_details": "role_rights_details",
    "parse_issues": "metadata_parse_issues", "code_usages": "metadata_code_usages", "dcs_schemas": "dcs_schemas", "dcs_datasets": "dcs_datasets",
}
WRITERS = ("ci_lang_a", "ci_lang_b", "ci_lang_c", "ci_lang_bsl", "ci_parse", "ci_xml", "ci_bsl_meta", "ci_bsl_parts", "ci_bsl_graph", "ci_bsl", "ci_index")
# Таблицы, у которых строка = файл или запись другого списка: кладут их не через поле.
MAKERS = {"files": ("ci_index", r"\bFileEntry\s*\{"), "file_contents": ("ci_index", r"\bFileEntry\s*\{"), "text_contents": ("ci_index", r"\balso_text\b"),
          "file_parse_issues": ("", r"\bIncomplete\s*\{|\bincomplete\s*[=:]\s*Some\b|\bParseIssue\s*\{"), "file_marks": ("ci_index", r"\bMarks::of\("), "procedure_enrichment": ("ci_bsl_graph", r"\bProcedureTerms\s*\{")}
# Прошивка SQLite: этих таблиц у порта нет намеренно, сами данные в них пустые или служебные.
SERVICE = re.compile(r"^(?:sqlite_|fts_|embedding_meta$|index_state$|module_variable_state$)")
SPECS = "/specs.rs"


def is_port(root: Path) -> bool:
    return (root / "crates/ci_tools/src/specs.rs").is_file()


def code_url(root: Path) -> str:
    """Где на GitHub лежат исходники порта этого коммита. Пусто, если у копии нет такого адреса: вести в репозиторий оригинала нельзя."""
    def git(*args: str) -> str:
        done = subprocess.run(["git", "-C", str(root), *args], capture_output=True, text=True, encoding="utf-8", check=False)
        return done.stdout.strip() if done.returncode == 0 else ""
    try:
        at = re.search(r"github\.com[:/]([\w.-]+/[\w.-]+?)(?:\.git)?/?$", git("remote", "get-url", "origin"))
        commit, folder = git("rev-parse", "HEAD"), git("rev-parse", "--show-prefix").strip("/")
    except OSError:  # git не установлен
        return ""
    return "/".join(x for x in (f"https://github.com/{at[1]}/blob", commit, folder) if x) if at and commit else ""


class PortProject(Project):
    """Исходники порта: корень - папка `rattle`."""
    test_dirs = ("scripts", "compare")
    acceptance = "../tests/mcp_full_acceptance.py"  # список инструментов приёмка порта берёт отсюда

    def doc_root(self) -> Path:
        return self.root.parent

    def documents(self) -> list[Path]:
        """Инструменты порта те же, поэтому их описывают и документы оригинала в корне репозитория."""
        top = self.root.parent
        return [*self.root.glob("*.md"), *top.glob("*.md"), *(top / "docs").rglob("*.md")]

    def _tables(self) -> dict[str, dict[str, Any]]:
        out: dict[str, dict[str, Any]] = {}
        schema = next(s for s in self.sources if s.rel.endswith("ci_sql/src/schema_sql.rs"))
        for start, _e, text in schema.strings:
            m = re.match(r"CREATE\s+TABLE\s+(\w+)", text)
            if m and not SERVICE.match(m.group(1)):
                out[m.group(1)] = {"kind": "table", "file": schema.rel, "line": schema.line(start), "readers": [], "writers": []}
        for f in self.funcs:
            if f.test:
                continue
            reads, writes = self._sql(f, out)
            for t in reads:
                out[t]["readers"].append(f.ref())
            for t in writes:
                out[t]["writers"].append(f.ref())
        return out

    def _sql(self, f: Func, tables: dict | None = None) -> tuple[set[str], set[str]]:
        tables = self.tables if tables is None else tables
        body = f.src.masked[f.body:f.end]
        reads = {t for t, rx in READS.items() if t in tables and re.search(rx, body)}
        if f.src.rel.endswith("ci_bsl_sql/src/tables.rs") and f.name == "load":  # запрос вправе назвать любую таблицу
            reads |= {t for _p, t in f.src.strings_in(f.body, f.end) if t in tables}
        writes: set[str] = set()
        if f.src.crate.startswith(WRITERS):
            for name in re.findall(r"\.\s*(\w+)\s*\.\s*(?:push|extend|append|insert|extend_from_slice)\(", body) + re.findall(r"\.\s*(\w+)\s*=(?!=)", body):
                if FIELDS.get(name) in tables:
                    writes.add(FIELDS[name])
        for table, (crate, rx) in MAKERS.items():
            if table in tables and f.src.crate.startswith(crate or WRITERS) and re.search(rx, body):
                writes.add(table)
        return reads, writes

    # ── инструменты ───────────────────────────────────────────────────────
    def _arms(self, name: str, crate: str) -> list[tuple[Func, int, int]]:
        """Ветки `"имя" => …`, которые выбирают обработчик: (функция, начало и конец ветки)."""
        out = []
        for f in self.funcs:
            if f.test or f.src.rel not in (f"crates/{crate}/src/lib.rs", "crates/ci_mcp/src/tools.rs"):
                continue
            for pos, text in f.src.strings_in(f.body, f.end):
                rest = f.src.masked[pos:f.end]
                m = re.match(r"[^\"]*\"[\s|\"]*=>\s*", rest)
                if text != name or not m:
                    continue
                a = pos + m.end()
                depth, b = 0, a
                while b < f.end:
                    ch = f.src.masked[b]
                    if ch in "([{":
                        depth += 1
                    elif ch in ")]}":
                        depth -= 1
                        if depth == 0 and ch == "}" and f.src.masked[a] == "{":
                            b += 1
                            break
                    elif ch == "," and depth == 0:
                        break
                    if depth < 0:
                        break
                    b += 1
                out.append((f, a, b))
        return out

    def _arm(self, f: Func, a: int, b: int) -> Func:
        return Func(f.name, f.src, a, a, b, "", f.owner, False)

    def tools(self) -> dict[str, dict[str, Any]]:
        tools: dict[str, dict[str, Any]] = {}
        for s in self.sources:
            if s.rel.endswith(SPECS):
                rows = [(p, t) for p, _e, t in s.strings]
                for (p, name), (_q, desc), (at, schema) in zip(rows, rows[1:], rows[2:]):
                    if re.fullmatch(r"[a-z_]+", name) and schema.lstrip().startswith("{"):
                        arms = self._arms(name, s.crate)
                        # Последний инструмент ветки `_ =>` находится по функции с его именем.
                        funcs = [self._arm(*arm) for arm in arms] or [f for f in self.by_name.get(name, []) if f.src.crate == s.crate]
                        tools[name] = self._tool(s, p, name, desc, at, schema, funcs)
            elif s.rel.endswith("/spec.rs"):  # bsl_sql: один инструмент на крейт
                lib = next(x for x in self.sources if x.rel == s.rel.replace("spec.rs", "lib.rs"))
                name = next((t for p, _e, t in lib.strings if "NAME: &str" in lib.masked[max(0, p - 30):p]), None)
                texts = [(p, t) for p, _e, t in s.strings]
                schema = next(((p, t) for p, t in texts if t.lstrip().startswith("{")), None)
                if name and schema:
                    funcs = [f for f in self.funcs if f.src is lib and f.name == "call_within"]
                    funcs += [f for f in self.funcs if f.src.rel == s.rel.replace("spec.rs", "tables.rs") and f.name == "load"]
                    tools[name] = self._tool(s, texts[0][0], name, max((t for _p, t in texts if t != schema[1]), key=len), *schema, funcs)
        return tools

    def _tool(self, s, pos: int, name: str, desc: str, at: int, schema: str, funcs: list[Func]) -> dict[str, Any]:
        if funcs:
            handler = funcs[0].ref()
            inner = self.callees(funcs[0])
            handler["name"] = inner[0].ref()["name"] if len(inner) == 1 else handler["name"]
        else:
            handler = {"name": name, "file": s.rel, "line": s.line(pos), "end": s.line(pos)}
        return {"origin": "1c" if s.crate.startswith("ci_bsl") else "core", "handler": handler, "_funcs": funcs, "description": desc, "struct": None,
                "_props": list(json.loads(schema).get("properties", {})), "_schema": (s, at, schema)}

    def param_reads(self, tool: dict[str, Any], names: list[str]) -> dict[str, dict[str, Any]]:
        """Параметр читается по имени: строка с ним рядом с `args` в одной из функций инструмента."""
        out: dict[str, dict[str, Any]] = {}
        s, at, schema = tool["_schema"]
        near = [f for f, _d in tool["_reach"]]
        # Разбор аргументов общий на крейт: `Args::window` читает limit и offset, `check` - предел ответа.
        shared = [f for f in self.funcs if not f.test and f.src.crate in (s.crate, "ci_tools") and f.src.rel.endswith(("/args.rs", "/check.rs", "/page.rs", "/cap.rs", "/json.rs"))]
        for name in names:
            m = re.search(r'"' + re.escape(name) + r'"\s*:', schema)
            decl = f"{s.rel}:{s.line(at) + schema[:m.start()].count(chr(10))}" if m else None
            found = next((f"{f.src.rel}:{f.src.line(p)}" for f in near for p, t in f.src.strings_in(f.body, f.end)
                          if t == name and re.search(r"\b(?:args|arguments|call|given)\b[^;{}]*$|\bfor\s+\w+\s+in\s+\[[^\]]*$", f.src.masked[max(f.body, p - 160):p])), None)
            found = found or next((f"{f.src.rel}:{f.src.line(p)}" for f in shared for p, t in f.src.strings_in(f.body, f.end) if t == name), None)
            # Правила ci_git: константы вида `const PATH: Rule = ("path", …)`.
            found = found or next((f"{x.rel}:{x.line(p)}" for x in self.sources if x.crate == s.crate and x.rel.endswith("/args.rs") for p, _e, t in x.strings
                                   if t == name and re.search(r"\bRule\b[^;]*$", x.masked[max(0, p - 200):p])), None)
            out[name] = {"read": bool(found), "at": found, "declared": decl, "alias": [], "doc": ""}
        return out
