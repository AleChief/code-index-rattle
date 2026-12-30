//! Обращения модуля к объектам метаданных. Порт `code_usages.rs`.
//!
//! Базовые каналы: менеджеры коллекций в коде, типы ссылок, тексты запросов и
//! полные имена в строках. Дополнительные: макеты, `ОбщийМодуль("Имя")`,
//! библиотеки картинок и стиля. Наборы не пересекаются по `usage_kind`.

use crate::meta_forms::{MetaMaps, contains};
use crate::names::{is_name, is_word, lower, lower_slice, slice};
use crate::preprocessor::{self, Condition, PP_MID, PP_OPEN, is_gap};
use crate::scan::{
    CallArgument, STRING_MARKER, ScannedLine, back_spaces, bracketed_managers, char_at,
    dotted_pairs, first_argument, has, path_triples, scan_line, skip_spaces, without_cr, word_end,
    word_start,
};
use crate::type_args::TypeArguments;
use std::collections::{HashMap, HashSet};

/// Одно обращение. Путь файла добавляет сборщик.
#[derive(Debug, Clone, PartialEq)]
pub struct Usage {
    /// `Document.Заказ`.
    pub object_ref: String,
    pub object_ref_key: String,
    /// Табличная часть, макет, форма или предопределённое значение.
    pub member_path: Option<String>,
    pub usage_kind: &'static str,
    /// С единицы.
    pub line: usize,
}

pub fn make_usage(
    canonical: &str,
    name: &str,
    member_path: Option<String>,
    usage_kind: &'static str,
    line: usize,
) -> Usage {
    usage_of(format!("{canonical}.{name}"), member_path, usage_kind, line)
}

fn usage_of(
    object_ref: String,
    member_path: Option<String>,
    usage_kind: &'static str,
    line: usize,
) -> Usage {
    Usage {
        object_ref_key: lower(object_ref.as_str()),
        object_ref,
        member_path,
        usage_kind,
        line,
    }
}

const FORM: &str = "form_via_literal";
const PREDEFINED: &str = "predefined_via_literal";
const DATA_LOCK: &str = "data_lock_via_literal";
const FULL_NAME: &str = "full_name_via_literal";

/// Третий сегмент полного имени стандартной формы.
const STANDARD_FORM_NAMES: &[&str] = &[
    "формаобъекта",
    "формасписка",
    "формавыбора",
    "формагруппы",
    "формавыборагруппы",
    "формазаписи",
    "формаотчета",
    "формавыборагруппыисписка",
    "формаварианта",
    "форманастроек",
    "objectform",
    "listform",
    "choiceform",
    "folderform",
    "folderchoiceform",
    "recordform",
    "reportform",
    "variantform",
    "settingsform",
];

const METHOD_BOUNDARIES: &[&str] = &[
    "процедура ",
    "функция ",
    "procedure ",
    "function ",
    "конецпроцедуры",
    "конецфункции",
    "endprocedure",
    "endfunction",
];

/// Обращение к типу табличной части: решается, когда известны псевдонимы модуля.
struct PendingType {
    row: usize,
    type_name: String,
    /// Номер литерала в модуле.
    literal: usize,
}

struct State {
    out: Vec<Usage>,
    in_string: bool,
    literals_before: usize,
    pending: Vec<PendingType>,
    /// Вызов, аргумент которого стоит на следующей строке.
    pending_call: Option<&'static str>,
    /// Переменные `Новый БлокировкаДанных` текущей процедуры.
    lock_vars: HashSet<String>,
    /// Код прошлой строки кончился `+`.
    prev_ends_plus: bool,
}

/// Всё, что индексатор берёт из модуля. `owner_ref` — владелец модуля
/// (`meta_forms::owner_ref_from_path`): ему приписываются макеты.
pub fn extract_for_index(maps: &MetaMaps, content: &str, owner_ref: Option<&str>) -> Vec<Usage> {
    let mut out = extract_code_usages(maps, content);
    out.append(&mut extract_extra_usages(maps, content, owner_ref));
    out
}

/// Базовые каналы.
pub fn extract_code_usages(maps: &MetaMaps, content: &str) -> Vec<Usage> {
    let mut state = State {
        out: Vec::new(),
        in_string: false,
        literals_before: 0,
        pending: Vec::new(),
        pending_call: None,
        lock_vars: HashSet::new(),
        prev_ends_plus: false,
    };
    let mut number = 0;
    for raw in content.split('\n') {
        number += 1;
        base_line(maps, &mut state, without_cr(raw), number);
    }
    if state.pending.is_empty() {
        return state.out;
    }
    let aliases = alias_rows(content, &state.pending);
    let mut out = Vec::with_capacity(state.out.len());
    let mut row = 0;
    for usage in state.out {
        if !aliases.contains(&row) {
            out.push(usage);
        }
        row += 1;
    }
    out
}

fn base_line(maps: &MetaMaps, state: &mut State, raw: &str, number: usize) {
    let started_in_string = state.in_string;
    let line = scan_line(raw, state.in_string);
    state.in_string = line.in_string;
    if !started_in_string && is_method_boundary(&line.code) {
        state.lock_vars.clear();
        state.pending_call = None;
    }
    if has(&line.code, '.') {
        for pair in dotted_pairs(&line.code) {
            if let Some(canonical) = maps.managers.get(lower(pair.first.as_str()).as_str()) {
                state
                    .out
                    .push(make_usage(canonical, &pair.second, None, "manager", number));
            }
        }
    }
    if has(&line.code, '[') {
        for (canonical, name) in bracketed_managers(maps, &line) {
            state.out.push(make_usage(
                canonical,
                name.as_str(),
                None,
                "manager",
                number,
            ));
        }
    }
    track_lock_assignments(&line.code, &mut state.lock_vars);
    let call_args = call_arguments(state, &line, started_in_string);
    let mut k = 0;
    while k < line.strings.len() {
        if line.strings[k].contains('.') {
            literal_usages(maps, state, &line, k, &call_args, started_in_string, number);
        }
        k += 1;
    }
    state.literals_before += line.strings.len();
    if let Some(last) = last_code_char(&line.code) {
        state.prev_ends_plus = last == '+';
    }
}

fn last_code_char(code: &[char]) -> Option<char> {
    let mut i = code.len();
    while i > 0 {
        i -= 1;
        if !is_gap(code[i]) {
            return Some(code[i]);
        }
    }
    None
}

fn first_code_place(code: &[char]) -> usize {
    let mut i = 0;
    while i < code.len() && is_gap(code[i]) {
        i += 1;
    }
    i
}

/// Литералы строки — аргументы вызовов, вместе с вызовом, открытым строкой выше.
fn call_arguments(
    state: &mut State,
    line: &ScannedLine,
    started_in_string: bool,
) -> Vec<(usize, &'static str)> {
    let code = &line.code;
    let mut args = Vec::new();
    let trailing = literal_call_args(code, &state.lock_vars, &mut args);
    if let Some(kind) = state.pending_call.take() {
        let at = first_code_place(code);
        if at >= code.len() {
            state.pending_call = Some(kind);
        } else if !started_in_string && code[at] == STRING_MARKER {
            let end = skip_spaces(code, at + 1);
            if end >= code.len() || code[end] == ',' || code[end] == ')' {
                args.push((0, kind));
            }
        }
    }
    if trailing.is_some() {
        state.pending_call = trailing;
    }
    args
}

fn literal_usages(
    maps: &MetaMaps,
    state: &mut State,
    line: &ScannedLine,
    k: usize,
    call_args: &[(usize, &'static str)],
    started_in_string: bool,
    number: usize,
) {
    let literal = line.strings[k].as_str();
    for (ordinal, kind) in call_args {
        if *ordinal == k {
            if let Some(usage) = call_usage(maps, kind, literal, number) {
                state.out.push(usage);
                return;
            }
            break;
        }
    }
    // Куски многострочного литерала и склейки — части собираемого текста.
    let first_of_open = k == 0 && started_in_string;
    let last_of_open = k + 1 == line.strings.len() && line.in_string;
    let glued = k == 0
        && state.prev_ends_plus
        && char_at(&line.code, first_code_place(&line.code)) == STRING_MARKER;
    if !first_of_open && !last_of_open && !glued && !concatenated(&line.code, k) {
        if let Some(usage) = full_name_usage(maps, literal, number) {
            state.out.push(usage);
            return;
        }
    }
    // Текст запроса начинается только с начала литерала.
    let kind = if !first_of_open && names_object_outside_query(literal) {
        FULL_NAME
    } else {
        "query"
    };
    for path in path_triples(literal) {
        let low = lower(path.first.as_str());
        // У типа табличной части за объектом всегда идёт имя части. Пара без
        // продолжения — псевдоним таблицы, а такие же пути рядом — его поля.
        let tabular = is_tabular_section_type(low.as_str());
        if tabular && has_bare_pair(literal, &format!("{}.{}", path.first, path.second)) {
            continue;
        }
        let ru_type = maps.ru_refs.get(low.as_str());
        if ru_type.is_none() {
            if let Some(canonical) = maps.singulars.get(low.as_str()) {
                state.out.push(make_usage(
                    canonical,
                    &path.second,
                    path.third,
                    kind,
                    number,
                ));
                continue;
            }
        }
        let found = match ru_type {
            Some(canonical) => Some(canonical),
            None => maps.en_refs.get(low.as_str()),
        };
        if let Some(canonical) = found {
            if tabular {
                state.pending.push(PendingType {
                    row: state.out.len(),
                    type_name: low,
                    literal: state.literals_before + k,
                });
            }
            state.out.push(make_usage(
                canonical,
                &path.second,
                None,
                "ref_type",
                number,
            ));
        }
    }
}

/// Литерал называет объект, но текстом запроса быть не может: навигационная ссылка
/// `e1cib/list/Справочник.Товары` или тип с пространством имён `{http://…}Справочник.Товары`.
fn names_object_outside_query(literal: &str) -> bool {
    let text = literal.trim();
    if let Some(head) = text.get(..6) {
        if head.eq_ignore_ascii_case("e1cib/") {
            return true;
        }
    }
    if !text.starts_with('{') {
        return false;
    }
    let name = match text.split_once('}') {
        Some((_, name)) => name,
        None => return false,
    };
    for part in name.split('.') {
        if !is_name(part) {
            return false;
        }
    }
    true
}

fn is_tabular_section_type(low: &str) -> bool {
    low.ends_with("табличнаячасть")
        || low.ends_with("табличнаячастьстрока")
        || low.ends_with("tabularsection")
        || low.ends_with("tabularsectionrow")
}

/// `pair` стоит в тексте отдельным словом, без продолжения через точку.
fn has_bare_pair(content: &str, pair: &str) -> bool {
    let content = lower(content);
    let pair = lower(pair);
    for (at, _) in content.match_indices(pair.as_str()) {
        let before = content[..at].chars().next_back();
        let after = content[at + pair.len()..].chars().next();
        if !joins(before) && !joins(after) {
            return true;
        }
    }
    false
}

fn joins(c: Option<char>) -> bool {
    match c {
        Some(c) => is_word(c) || c == '.',
        None => false,
    }
}

/// Литералы — первые аргументы вызовов, которые принимают полное имя формы,
/// предопределённого значения или пространства блокировки. Возвращает вызов,
/// чей аргумент перенесён на следующую строку.
fn literal_call_args(
    code: &[char],
    lock_vars: &HashSet<String>,
    out: &mut Vec<(usize, &'static str)>,
) -> Option<&'static str> {
    if !has(code, '(') {
        return None;
    }
    let mut trailing = None;
    let mut i = 0;
    while i < code.len() {
        if !is_word(code[i]) {
            i += 1;
            continue;
        }
        let start = i;
        i = word_end(code, i);
        // Метод чужого объекта может значить другое.
        let after_dot = start > 0 && code[start - 1] == '.';
        let kind = match (lower_slice(code, start, i).as_str(), after_dot) {
            ("открытьформу" | "получитьформу" | "openform" | "getform", false) => {
                FORM
            }
            ("предопределенноезначение" | "predefinedvalue", false) => {
                PREDEFINED
            }
            ("добавить" | "add", true) => {
                if !receiver_is_lock(code, start - 1, lock_vars) {
                    continue;
                }
                DATA_LOCK
            }
            _ => continue,
        };
        match first_argument(code, i) {
            CallArgument::NextLine => trailing = Some(kind),
            CallArgument::Literal { ordinal, end } => {
                if end >= code.len() || code[end] == ',' || code[end] == ')' {
                    out.push((ordinal, kind));
                }
            }
            _ => {}
        }
    }
    trailing
}

/// Перед точкой на месте `dot` стоит переменная блокировки, а не цепочка.
fn receiver_is_lock(code: &[char], dot: usize, lock_vars: &HashSet<String>) -> bool {
    if lock_vars.is_empty() {
        return false;
    }
    let start = word_start(code, dot);
    if start == dot || (start > 0 && code[start - 1] == '.') {
        return false;
    }
    lock_vars.contains(lower_slice(code, start, dot).as_str())
}

/// Ведёт набор переменных, которым присвоен `Новый БлокировкаДанных`.
fn track_lock_assignments(code: &[char], lock_vars: &mut HashSet<String>) {
    let mut eq = 0;
    while eq < code.len() {
        if code[eq] == '=' && !(eq > 0 && (code[eq - 1] == '<' || code[eq - 1] == '>')) {
            let end = back_spaces(code, eq);
            let start = word_start(code, end);
            let before = back_spaces(code, start);
            // Слева от имени — только начало оператора.
            if start != end && (before == 0 || code[before - 1] == ';') {
                let name = lower_slice(code, start, end);
                if is_new_lock(code, eq + 1) {
                    lock_vars.insert(name);
                } else {
                    lock_vars.remove(name.as_str());
                }
            }
        }
        eq += 1;
    }
}

fn is_new_lock(code: &[char], from: usize) -> bool {
    let mut start = from;
    while start < code.len() && !is_word(code[start]) {
        start += 1;
    }
    let end = word_end(code, start);
    match lower_slice(code, start, end).as_str() {
        "новый" | "new" => {}
        _ => return false,
    }
    let mut second = end;
    while second < code.len() && !is_word(code[second]) {
        second += 1;
    }
    match lower_slice(code, second, word_end(code, second)).as_str() {
        "блокировкаданных" | "datalock" => true,
        _ => false,
    }
}

/// Начало или конец процедуры.
fn is_method_boundary(code: &[char]) -> bool {
    let mut start = 0;
    while start < code.len() && code[start].is_whitespace() {
        start += 1;
    }
    // Большинство строк отсеивает первая буква.
    match lower_slice(code, start, code.len().min(start + 1)).as_str() {
        "п" | "ф" | "к" | "а" | "p" | "f" | "e" | "a" => {}
        _ => return false,
    }
    let line = lower_slice(code, start, code.len());
    let mut low = line.as_str();
    if let Some(rest) = low.strip_prefix("асинх ") {
        low = rest;
    } else if let Some(rest) = low.strip_prefix("async ") {
        low = rest;
    }
    let low = low.trim_start();
    for keyword in METHOD_BOUNDARIES {
        if low.starts_with(*keyword) {
            return true;
        }
    }
    false
}

/// Литерал склеен через `+` с соседним выражением.
fn concatenated(code: &[char], ordinal: usize) -> bool {
    let mut at = 0;
    let mut left = ordinal;
    while at < code.len() {
        if code[at] == STRING_MARKER {
            if left == 0 {
                let before = back_spaces(code, at);
                return (before > 0 && code[before - 1] == '+')
                    || char_at(code, skip_spaces(code, at + 1)) == '+';
            }
            left -= 1;
        }
        at += 1;
    }
    false
}

/// Полное имя из литерала: вид объекта и сегменты.
struct FullName {
    canonical: &'static str,
    parts: Vec<String>,
}

/// `None` — литерал не `Вид.Имя[.Член…]` целиком.
fn full_name(maps: &MetaMaps, literal: &str) -> Option<FullName> {
    let mut parts = Vec::new();
    for part in literal.trim().split('.') {
        if !is_name(part) {
            return None;
        }
        parts.push(part.to_string());
    }
    if parts.len() < 2 {
        return None;
    }
    let canonical = *maps.singulars.get(lower(parts[0].as_str()).as_str())?;
    Some(FullName { canonical, parts })
}

impl FullName {
    fn third(&self) -> Option<String> {
        self.parts.get(2).cloned()
    }

    /// `Вид.Имя.Форма.Ф` → `Form.Ф`.
    fn named_form(&self) -> Option<String> {
        if self.parts.len() != 4 {
            return None;
        }
        match lower(self.parts[2].as_str()).as_str() {
            "форма" | "form" => Some(format!("Form.{}", self.parts[3])),
            _ => None,
        }
    }

    fn usage(&self, member: Option<String>, kind: &'static str, line: usize) -> Usage {
        make_usage(self.canonical, self.parts[1].as_str(), member, kind, line)
    }
}

fn full_name_usage(maps: &MetaMaps, literal: &str, line: usize) -> Option<Usage> {
    let name = full_name(maps, literal)?;
    if let Some(form) = name.named_form() {
        return Some(name.usage(Some(form), FORM, line));
    }
    let third = name.third();
    let mut kind = FULL_NAME;
    if name.parts.len() == 3
        && contains(STANDARD_FORM_NAMES, lower(name.parts[2].as_str()).as_str())
    {
        kind = FORM;
    }
    Some(name.usage(third, kind, line))
}

/// Обращение по литералу — аргументу вызова. `None` — литерал разбирается обычным путём.
fn call_usage(maps: &MetaMaps, kind: &'static str, literal: &str, line: usize) -> Option<Usage> {
    let name = full_name(maps, literal)?;
    let count = name.parts.len();
    let member = match kind {
        DATA_LOCK if count <= 3 => name.third(),
        FORM if count <= 3 => name.third(),
        FORM => Some(name.named_form()?),
        PREDEFINED if count == 3 => name.third(),
        _ => return None,
    };
    Some(name.usage(member, kind, line))
}

/// Номера строк `pending`, где имя типа оказалось псевдонимом таблицы.
fn alias_rows(content: &str, pending: &[PendingType]) -> HashSet<usize> {
    let mut in_string = false;
    let mut code: Vec<char> = Vec::new();
    let mut conditions: Vec<Option<Condition>> = Vec::new();
    // Имя → литералы со словом `КАК` и с самим именем: они могут быть разными.
    let mut aliases: HashMap<String, Vec<(usize, usize)>> = HashMap::new();
    let mut last_keyword: Option<usize> = None;
    let mut ordinal = 0;
    for raw in content.split('\n') {
        let line = scan_line(without_cr(raw), in_string);
        in_string = line.in_string;
        let text = slice(&line.code, 0, line.code.len());
        if text.trim_start().starts_with('#') && line.strings.is_empty() {
            if let Some(mark) = preprocessor::mark(text.as_str()) {
                if mark == PP_OPEN || mark == PP_MID {
                    conditions.push(preprocessor::condition(text.as_str()));
                }
                code.push(mark);
            }
        } else {
            code.extend_from_slice(&line.code);
        }
        code.push('\n');
        for literal in &line.strings {
            for word in words(lower(literal).as_str()) {
                let is_keyword = word == "как" || word == "as";
                if let Some(keyword) = last_keyword {
                    match aliases.get_mut(word.as_str()) {
                        Some(places) => places.push((keyword, ordinal)),
                        None => {
                            aliases.insert(word, vec![(keyword, ordinal)]);
                        }
                    }
                }
                last_keyword = if is_keyword { Some(ordinal) } else { None };
            }
            ordinal += 1;
        }
    }
    let mut rows = HashSet::new();
    let mut declared = false;
    for item in pending {
        declared = declared || aliases.contains_key(item.type_name.as_str());
    }
    if !declared {
        return rows;
    }
    let types = TypeArguments::new(code, conditions);
    for item in pending {
        if let Some(declarations) = aliases.get(item.type_name.as_str()) {
            if !types.is_reference(item.literal, declarations) {
                rows.insert(item.row);
            }
        }
    }
    rows
}

fn words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    for c in text.chars() {
        if is_word(c) {
            word.push(c);
        } else if !word.is_empty() {
            out.push(word);
            word = String::new();
        }
    }
    if !word.is_empty() {
        out.push(word);
    }
    out
}

/// Дополнительные каналы: библиотеки картинок и стиля, макеты, общие модули по имени.
pub fn extract_extra_usages(maps: &MetaMaps, content: &str, owner_ref: Option<&str>) -> Vec<Usage> {
    let mut out = Vec::new();
    let mut open = OpenCall::None;
    let mut in_string = false;
    let mut number = 0;
    for raw in content.split('\n') {
        number += 1;
        let line = scan_line(without_cr(raw), in_string);
        in_string = line.in_string;
        if has(&line.code, '.') {
            for pair in dotted_pairs(&line.code) {
                if pair.not_a_ref {
                    continue;
                }
                let low = lower(pair.first.as_str());
                if let Some((canonical, kind)) = maps.globals.get(low.as_str()) {
                    out.push(make_usage(canonical, &pair.second, None, kind, number));
                }
            }
        }
        if has(&line.code, '(') {
            template_calls(maps, &line, number, owner_ref, &mut out);
        }
        common_module_literals(maps, &line, number, &mut open, &mut out);
    }
    out
}

/// Вызовы `ПолучитьМакет` и `ПолучитьОбщийМакет`. Владелец макета — менеджер слева,
/// иначе владелец модуля; без владельца остаётся пара `Template` + имя.
fn template_calls(
    maps: &MetaMaps,
    line: &ScannedLine,
    number: usize,
    owner_ref: Option<&str>,
    out: &mut Vec<Usage>,
) {
    let code = &line.code;
    let mut i = 0;
    while i < code.len() {
        if !is_word(code[i]) {
            i += 1;
            continue;
        }
        let start = i;
        i = word_end(code, i);
        let common = match lower_slice(code, start, i).as_str() {
            "получитьмакет" | "gettemplate" => false,
            "получитьобщиймакет" | "getcommontemplate" => true,
            _ => continue,
        };
        let chain = if start > 0 && code[start - 1] == '.' {
            receiver_chain(code, start - 1)
        } else {
            Vec::new()
        };
        let method = start > 0 && code[start - 1] == '.';
        let manager = manager_owner(maps, &chain);
        let mut name = None;
        match first_argument(code, i) {
            CallArgument::NotCall => continue,
            CallArgument::Literal { ordinal, end } => {
                // За литералом сразу скобка: иначе это склейка или второй аргумент.
                if char_at(code, end) == ')' {
                    i = end + 1;
                    name = line.strings.get(ordinal);
                }
            }
            _ => {}
        }
        let name = match name {
            Some(name) if is_name(name.as_str()) => name.clone(),
            _ => {
                // Имя собирается при выполнении: макеты владельца нельзя считать
                // неиспользуемыми.
                let owner = match &manager {
                    Some(owner) => Some(owner.as_str()),
                    None => owner_ref,
                };
                if let (Some(owner), false) = (owner, common) {
                    let kind = "template_call_non_literal";
                    out.push(usage_of(owner.to_string(), None, kind, number));
                }
                continue;
            }
        };
        let kind = if manager.is_some() {
            "template_call_via_manager"
        } else if common {
            "common_template_call"
        } else if !method || is_own_object(&chain) {
            "template_call"
        } else {
            "template_call_via_receiver"
        };
        let object_ref = if let Some(owner) = manager {
            owner
        } else if common {
            format!("CommonTemplate.{name}")
        } else if let Some(owner) = owner_ref {
            format!("{owner}.Template.{name}")
        } else {
            "Template".to_string()
        };
        out.push(usage_of(object_ref, Some(name), kind, number));
    }
}

fn is_own_object(chain: &[String]) -> bool {
    if chain.len() != 1 {
        return false;
    }
    match lower(chain[0].as_str()).as_str() {
        "этотобъект" | "объект" | "thisobject" | "object" => true,
        _ => false,
    }
}

/// `Справочники.Товары` перед методом → `Catalog.Товары`.
fn manager_owner(maps: &MetaMaps, chain: &[String]) -> Option<String> {
    if chain.len() < 2 {
        return None;
    }
    let canonical = maps.managers.get(lower(chain[0].as_str()).as_str())?;
    Some(format!("{}.{}", canonical, chain[1]))
}

/// Слова цепочки `А.Б.В` перед точкой на месте `dot`, слева направо.
fn receiver_chain(code: &[char], dot: usize) -> Vec<String> {
    let mut words = Vec::new();
    let mut end = dot;
    loop {
        if end == 0 {
            // Цепочка начинается с точки: приёмник записан строкой выше.
            return Vec::new();
        }
        let start = word_start(code, end);
        if start == end {
            break;
        }
        words.push(slice(code, start, end));
        if start == 0 || code[start - 1] != '.' {
            break;
        }
        end = start - 1;
    }
    words.reverse();
    words
}

/// Вызов `ОбщийМодуль(`, который не кончился на своей строке.
enum OpenCall {
    None,
    /// Ждём аргумент.
    Argument,
    /// Аргумент прочитан, ждём закрывающую скобку.
    Closing(Usage),
}

/// Обращение по аргументу `ОбщийМодуль("…")`. `"РегистрыСведений.Цены"` — менеджер объекта.
/// `None` — это не имя.
fn common_module_usage(maps: &MetaMaps, literal: &str, number: usize) -> Option<Usage> {
    let (canonical, name, kind) = match literal.split_once('.') {
        None => ("CommonModule", literal, "common_module_via_literal"),
        Some((manager, name)) => (
            *maps.managers.get(lower(manager).as_str())?,
            name,
            FULL_NAME,
        ),
    };
    if is_name(name) {
        Some(make_usage(canonical, name, None, kind, number))
    } else {
        None
    }
}

/// Продолжает вызов с прошлых строк. Пустая строка и комментарий его не рвут.
fn continue_open_call(
    maps: &MetaMaps,
    line: &ScannedLine,
    number: usize,
    open: &mut OpenCall,
    out: &mut Vec<Usage>,
) {
    let code = &line.code;
    let mut at = first_code_place(code);
    if at >= code.len() {
        return;
    }
    let usage = match std::mem::replace(open, OpenCall::None) {
        OpenCall::None => return,
        OpenCall::Closing(usage) => usage,
        OpenCall::Argument => {
            if code[at] != STRING_MARKER {
                return;
            }
            at = skip_spaces(code, at + 1);
            let literal = match line.strings.first() {
                Some(literal) => literal.as_str(),
                None => return,
            };
            match common_module_usage(maps, literal, number) {
                Some(usage) => usage,
                None => return,
            }
        }
    };
    if at >= code.len() {
        *open = OpenCall::Closing(usage);
    } else if code[at] == ')' {
        out.push(usage);
    }
}

/// `ОбщийМодуль("Имя")`, в том числе через модуль. Аргумент и скобка могут стоять на
/// следующих строках, номер строки — у литерала.
fn common_module_literals(
    maps: &MetaMaps,
    line: &ScannedLine,
    number: usize,
    open: &mut OpenCall,
    out: &mut Vec<Usage>,
) {
    continue_open_call(maps, line, number, open, out);
    let code = &line.code;
    if !has(code, '(') {
        return;
    }
    let mut i = 0;
    while i < code.len() {
        if !is_word(code[i]) {
            i += 1;
            continue;
        }
        let start = i;
        i = word_end(code, i);
        match lower_slice(code, start, i).as_str() {
            "общиймодуль" | "commonmodule" => {}
            _ => continue,
        }
        match first_argument(code, i) {
            CallArgument::NextLine => {
                *open = OpenCall::Argument;
                return;
            }
            CallArgument::Literal { ordinal, end } => {
                let usage = match line.strings.get(ordinal) {
                    Some(literal) => common_module_usage(maps, literal.as_str(), number),
                    None => None,
                };
                if end >= code.len() {
                    if let Some(usage) = usage {
                        *open = OpenCall::Closing(usage);
                    }
                    return;
                }
                if code[end] == ')' {
                    i = end + 1;
                    if let Some(usage) = usage {
                        out.push(usage);
                    }
                }
            }
            _ => {}
        }
    }
}
