//! Разбор модулей BSL: процедуры и функции, вызовы, переменные модуля.
//!
//! Работает по потоку токенов за линейное время, без рекурсии: структура BSL
//! плоская, а вызов узнаётся по имени перед скобкой.

pub mod lexer;

use crate::text::{CallSpan, NONE, finish_calls, owner_name, slice};
use ci_base::lines::LineIndex;
use ci_base::types::{ParseIncomplete, ParseResult, ParsedFunction, ParsedVariable, node_hash};
use lexer::{Kind, Kw, Lexed, Pre, Token, lower_key, tokenize};

/// Метка вызова метода у результата выражения.
const RESULT_CALL_PREFIX: &str = "().";

const LOST_REASON: &str = "синтаксическая ошибка: часть процедур и функций не разобрана";

/// Границы процедуры или функции в номерах токенов.
#[derive(Debug, Clone, Default)]
struct Method {
    /// Первый токен (`Асинх` либо `Процедура`).
    first: usize,
    is_async: bool,
    is_function: bool,
    name: usize,
    open: usize,
    close: usize,
    export: bool,
    /// Токен после последнего токена тела.
    after: usize,
    /// Конец текста в байтах.
    end: usize,
}

struct HeaderName {
    name: usize,
    /// Последнее имя на строке самого слова `Процедура` (NONE — его там нет).
    own: usize,
    open: usize,
}

pub fn parse(source: &str) -> ParseResult {
    let stripped = strip_extension_directives(source);
    let lexed = tokenize(stripped.as_str());
    let tokens = &lexed.tokens;
    let lines = LineIndex::new(source);
    let mut result = ParseResult {
        lines_total: source.lines().count(),
        ..ParseResult::default()
    };

    let methods = find_methods(source, &lexed);
    for method in &methods {
        result
            .functions
            .push(function_record(source, tokens, method, &lines));
    }
    let mut calls: Vec<CallSpan> = Vec::new();
    collect_calls(source, tokens, &methods, &mut calls);
    finish_calls(&mut result, calls, &lines);
    collect_variables(source, tokens, &methods, &lines, &mut result);
    result.incomplete = lost_declarations(source, tokens, &lines, &result);
    result
}

// ── Маркеры расширений ────────────────────────────────────────────────────

/// Начало строки совпадает с одним из слов (`#Удаление`, `# Удаление`; регистр
/// не важен).
fn directive_starts(line: &str, words: &[&str]) -> bool {
    let trimmed = line.trim_start();
    let rest = match trimmed.strip_prefix('#') {
        Some(rest) => rest.trim_start_matches([' ', '\t']),
        None => return false,
    };
    let mut head = String::new();
    let mut count = 0;
    for c in rest.chars() {
        if count == 16 {
            break;
        }
        head.push(c);
        count += 1;
    }
    let head = lower_key(head.as_str());
    for word in words {
        if head.starts_with(*word) {
            return true;
        }
    }
    false
}

/// Затереть пробелами маркеры `#Вставка`/`#Удаление` и сами удаляемые строки:
/// в скомпилированный модуль они не попадают, а оборвать литерал могут. Длина
/// и позиции сохраняются.
fn strip_extension_directives(source: &str) -> String {
    let mut out: Vec<u8> = Vec::with_capacity(source.len());
    let mut in_deleted = false;
    for line in source.split_inclusive('\n') {
        let starts = directive_starts(line, &["удаление", "delete"]);
        let ends = directive_starts(line, &["конецудаления", "enddelete"]);
        let insert = directive_starts(line, &["вставка", "конецвставки", "insert", "endinsert"]);
        if starts {
            in_deleted = true;
        }
        let wipe = starts || ends || insert || in_deleted;
        for &b in line.as_bytes() {
            if wipe && b != b'\t' && b != b'\n' && b != b'\r' {
                out.push(b' ');
            } else {
                out.push(b);
            }
        }
        if ends {
            in_deleted = false;
        }
    }
    match String::from_utf8(out) {
        Ok(text) => text,
        Err(_) => String::from(source),
    }
}

// ── Процедуры и функции ───────────────────────────────────────────────────

fn kind_at(tokens: &[Token], index: usize) -> Kind {
    if index < tokens.len() {
        tokens[index].kind
    } else {
        Kind::Unknown
    }
}

fn is_punct(tokens: &[Token], index: usize, byte: u8) -> bool {
    kind_at(tokens, index) == Kind::Punct(byte)
}

fn is_header(kind: Kind) -> bool {
    kind == Kind::Kw(Kw::Procedure) || kind == Kind::Kw(Kw::Function)
}

/// Имя и открывающая скобка заголовка с позиции `at`. Непонятное между словом
/// `Процедура` и скобкой пропускается, именем остаётся последний идентификатор
/// (`Имя.Вторая(`), а без него — число, как в оригинале.
fn read_name(source: &str, tokens: &[Token], at: usize) -> Option<HeaderName> {
    let mut found = HeaderName {
        name: NONE,
        own: NONE,
        open: NONE,
    };
    let mut below = false;
    let mut i = at + 1;
    while i < tokens.len() && !is_punct(tokens, i, b'(') {
        let kind = tokens[i].kind;
        if is_header(kind) || is_method_end(kind) {
            return None;
        }
        below = below || slice(source, tokens[i - 1].end, tokens[i].start).contains('\n');
        // Цифра вплотную к чужой букве, `𐐀3(`, — кусок того же слова.
        let number = kind == Kind::Number
            && tokens[i - 1].end < tokens[i].start
            && kind_at(tokens, found.name) != Kind::Ident;
        if kind == Kind::Ident || number {
            found.name = i;
            if !below {
                found.own = i;
            }
        }
        i += 1;
    }
    if i >= tokens.len() || found.name == NONE {
        return None;
    }
    found.open = i;
    Some(found)
}

/// Найти заголовок с позиции `at`: имя, скобки параметров, `Экспорт`.
fn read_header(source: &str, tokens: &[Token], at: usize) -> Option<Method> {
    let is_async = at > 0 && kind_at(tokens, at - 1) == Kind::Kw(Kw::Async);
    let mut method = Method {
        first: if is_async { at - 1 } else { at },
        is_async,
        is_function: tokens[at].kind == Kind::Kw(Kw::Function),
        ..Method::default()
    };
    let header = read_name(source, tokens, at)?;
    method.name = header.name;
    method.open = header.open;
    let mut i = header.open;
    let mut depth = 0;
    let mut close = NONE;
    while i < tokens.len() {
        let kind = tokens[i].kind;
        if kind == Kind::Punct(b'(') {
            depth += 1;
        } else if kind == Kind::Punct(b')') {
            depth -= 1;
            if depth == 0 {
                close = i;
                break;
            }
        } else if is_header(kind) || is_method_end(kind) || kind == Kind::Punct(b';') {
            break;
        }
        i += 1;
    }
    if close == NONE {
        close = unclosed_parameters(tokens, method.open);
    }
    if header.name != header.own && is_punct(tokens, close + 1, b';') {
        // `Процедура Имя` без скобок, а на следующей строке уже тело: `Б(А);`.
        method.name = header.own;
        if method.name == NONE {
            return None;
        }
    }
    method.close = close;
    method.export = kind_at(tokens, close + 1) == Kind::Kw(Kw::Export);
    Some(method)
}

/// Список параметров без закрывающей скобки кончается там, где кончаются
/// параметры: `Знач Имя = Значение`, через запятую.
fn unclosed_parameters(tokens: &[Token], open: usize) -> usize {
    let mut last = open;
    let mut i = open + 1;
    loop {
        if kind_at(tokens, i) == Kind::Kw(Kw::Val) {
            i += 1;
        }
        if kind_at(tokens, i) != Kind::Ident {
            return last;
        }
        last = i;
        i += 1;
        if is_punct(tokens, i, b'=') && i + 1 < tokens.len() {
            last = i + 1;
            i += 2;
        }
        if !is_punct(tokens, i, b',') {
            return last;
        }
        i += 1;
    }
}

fn is_method_end(kind: Kind) -> bool {
    kind == Kind::Kw(Kw::EndProcedure) || kind == Kind::Kw(Kw::EndFunction)
}

/// Где кончается тело метода.
struct BodyScan {
    /// Закрывающее слово либо NONE.
    end: usize,
    /// Следующий заголовок раньше закрывающего слова (NONE — его нет).
    next: usize,
    /// Директива, закрывающая `#Если`/`#Область` снаружи метода.
    boundary: usize,
}

/// Просмотреть тело от токена `from` до закрывающего слова либо следующего
/// заголовка. Метод закрывает и чужое слово (`Процедура … КонецФункции`): искать
/// своё дальше значило бы проглотить следующие методы.
fn scan_body(tokens: &[Token], from: usize) -> BodyScan {
    let mut scan = BodyScan {
        end: NONE,
        next: NONE,
        boundary: NONE,
    };
    let mut directives = 0;
    let mut i = from;
    while i < tokens.len() {
        let kind = tokens[i].kind;
        if is_method_end(kind) {
            scan.end = i;
            break;
        }
        if is_header(kind) {
            scan.next = i;
            break;
        }
        if let Kind::Pre(pre) = kind {
            if pre == Pre::If || pre == Pre::Region {
                directives += 1;
            } else if directives == 0 {
                if scan.boundary == NONE {
                    scan.boundary = i;
                }
            } else if pre == Pre::EndIf || pre == Pre::EndRegion {
                directives -= 1;
            }
        }
        i += 1;
    }
    scan
}

fn directive_depth(kind: Kind, depth: usize) -> usize {
    match kind {
        Kind::Pre(Pre::If) | Kind::Pre(Pre::Region) => depth + 1,
        Kind::Pre(Pre::EndIf) | Kind::Pre(Pre::EndRegion) => depth.saturating_sub(1),
        _ => depth,
    }
}

fn find_methods(source: &str, lexed: &Lexed) -> Vec<Method> {
    let tokens = &lexed.tokens;
    let mut methods: Vec<Method> = Vec::new();
    // Сколько `#Если`/`#Область` открыто вокруг метода.
    let mut outer = 0;
    let mut i = 0;
    while i < tokens.len() {
        if !is_header(tokens[i].kind) {
            outer = directive_depth(tokens[i].kind, outer);
            i += 1;
            continue;
        }
        let mut method = match read_header(source, tokens, i) {
            Some(method) => method,
            None => {
                i += 1;
                continue;
            }
        };
        let scan = scan_body(tokens, method.close + 1);
        if scan.end != NONE {
            method.after = scan.end + 1;
            method.end = tokens[scan.end].end;
        } else if scan.boundary != NONE && outer > 0 {
            method.after = scan.boundary;
            method.end = tokens[scan.boundary - 1].end;
        } else if scan.next != NONE {
            // Закрывающего слова нет: метод кончается перед следующим заголовком.
            let mut next = scan.next;
            if next > 0 && kind_at(tokens, next - 1) == Kind::Kw(Kw::Async) {
                next -= 1;
            }
            method.after = next;
            method.end = if next > 0 { tokens[next - 1].end } else { 0 };
            if next < lexed.comment_end.len() && lexed.comment_end[next] > method.end {
                method.end = lexed.comment_end[next];
            }
        } else {
            // Файл оборван: метод идёт до конца.
            method.after = tokens.len();
            method.end = tokens[tokens.len() - 1].end;
        }
        let after = method.after.max(i + 1);
        while i < after {
            outer = directive_depth(tokens[i].kind, outer);
            i += 1;
        }
        methods.push(method);
    }
    methods
}

fn token_text<'a>(source: &'a str, tokens: &[Token], index: usize) -> &'a str {
    if index < tokens.len() {
        slice(source, tokens[index].start, tokens[index].end)
    } else {
        ""
    }
}

fn function_record(
    source: &str,
    tokens: &[Token],
    method: &Method,
    lines: &LineIndex,
) -> ParsedFunction {
    let start = tokens[method.first].start;
    let body = slice(source, start, method.end);
    let mut args = String::from(slice(
        source,
        tokens[method.open].start,
        tokens[method.close].end,
    ));
    if method.export {
        args.push_str(" Экспорт");
    }
    let directive = read_directive(source, tokens, method.first);
    let mut docstring = String::from(if method.is_function {
        "function"
    } else {
        "procedure"
    });
    if !directive.text.is_empty() {
        docstring.push(' ');
        docstring.push_str(directive.text.as_str());
    }
    if method.export {
        docstring.push_str(" export");
    }
    if let (Some(kind), Some(target)) = (&directive.override_type, &directive.override_target) {
        docstring.push_str(" override:");
        docstring.push_str(kind.as_str());
        docstring.push('(');
        docstring.push_str(target.as_str());
        docstring.push(')');
    }
    ParsedFunction {
        name: String::from(token_text(source, tokens, method.name)),
        qualified_name: None,
        line_start: lines.line_of(start),
        line_end: lines.line_of(method.end),
        args: Some(args),
        return_type: None,
        docstring: Some(docstring),
        body: String::from(body),
        is_async: method.is_async,
        node_hash: node_hash(body),
        override_type: directive.override_type,
        override_target: directive.override_target,
    }
}

// ── Директивы и аннотации ─────────────────────────────────────────────────

#[derive(Debug, Clone, Default)]
struct Directive {
    /// Тексты аннотаций через пробел, повтор одной и той же — один раз.
    text: String,
    override_type: Option<String>,
    override_target: Option<String>,
}

fn override_of(annotation: &str) -> Option<&'static str> {
    let lower = lower_key(annotation.trim_start_matches('&'));
    match lower.as_str() {
        "перед" | "before" => Some("Перед"),
        "после" | "after" => Some("После"),
        "вместо" | "around" => Some("Вместо"),
        "изменениеиконтроль" | "changeandvalidate" => Some("ИзменениеИКонтроль"),
        _ => None,
    }
}

/// Аннотации непосредственно перед методом: `&НаСервере`, `&Вместо("Имя")` — в
/// любом порядке; комментарии между ними в потоке токенов не видны.
fn read_directive(source: &str, tokens: &[Token], first: usize) -> Directive {
    // Пары (аннотация, литерал-цель либо NONE), от ближней к дальней.
    let mut found: Vec<(usize, usize)> = Vec::new();
    let mut i = first;
    while i > 0 {
        if tokens[i - 1].kind == Kind::Annotation {
            if override_of(token_text(source, tokens, i - 1)).is_some() {
                break;
            }
            found.push((i - 1, NONE));
            i -= 1;
        } else if i >= 4
            && is_punct(tokens, i - 1, b')')
            && tokens[i - 2].kind == Kind::Str
            && is_punct(tokens, i - 3, b'(')
            && tokens[i - 4].kind == Kind::Annotation
            && override_of(token_text(source, tokens, i - 4)).is_some()
        {
            found.push((i - 4, i - 2));
            i -= 4;
        } else {
            break;
        }
    }
    let mut out = Directive::default();
    let mut seen: Vec<String> = Vec::new();
    let mut k = found.len();
    while k > 0 {
        k -= 1;
        let (annotation, target) = found[k];
        let text = token_text(source, tokens, annotation);
        let key = lower_key(text);
        let mut repeated = false;
        for old in &seen {
            if old.as_str() == key.as_str() {
                repeated = true;
            }
        }
        if !repeated {
            if !out.text.is_empty() {
                out.text.push(' ');
            }
            out.text.push_str(text);
            seen.push(key);
        }
        if out.override_type.is_none() {
            if let Some(kind) = override_of(text) {
                out.override_type = Some(String::from(kind));
                out.override_target = Some(String::from(literal_content(token_text(
                    source, tokens, target,
                ))));
            }
        }
    }
    out
}

/// Содержимое литерала до конца его первой строки (узел `string_content`).
fn literal_content(literal: &str) -> &str {
    let mut end = literal.len();
    let bytes = literal.as_bytes();
    let mut i = 1;
    let mut multiline = false;
    while i < bytes.len() {
        if bytes[i] == b'\n' || bytes[i] == b'\r' {
            end = i;
            multiline = true;
            break;
        }
        i += 1;
    }
    if !multiline && end > 1 {
        end -= 1;
    }
    slice(literal, 1, end)
}

// ── Вызовы ────────────────────────────────────────────────────────────────

/// Пары скобок: для закрывающей — номер открывающей. `;` внутри скобок не
/// бывает, поэтому на ней незакрытые скобки забываются.
fn match_brackets(tokens: &[Token]) -> Vec<usize> {
    let mut pairs = vec![NONE; tokens.len()];
    let mut stack: Vec<(usize, u8)> = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        match tokens[i].kind {
            Kind::Punct(b'(') => stack.push((i, b')')),
            Kind::Punct(b'[') => stack.push((i, b']')),
            Kind::Punct(b')') | Kind::Punct(b']') => {
                if let Some((open, close)) = stack.pop() {
                    if tokens[i].kind == Kind::Punct(close) {
                        pairs[i] = open;
                    } else {
                        stack.push((open, close));
                    }
                }
            }
            Kind::Punct(b';') => stack.clear(),
            _ => {}
        }
        i += 1;
    }
    pairs
}

/// Цепочка доступа (`А.Б(1)[2]`), которая кончается на токене.
#[derive(Debug, Clone, Copy)]
struct Chain {
    /// Первый токен. NONE — цепочка начинается не с имени: `"а".Б`, `(а + б).Б`.
    first: usize,
    /// Одни имена через точку, без пробелов, скобок и индексов.
    plain: bool,
}

const NO_CHAIN: Chain = Chain {
    first: NONE,
    plain: false,
};

fn chains(tokens: &[Token], pairs: &[usize]) -> Vec<Chain> {
    let mut chain = vec![NO_CHAIN; tokens.len()];
    let mut i = 0;
    while i < tokens.len() {
        match tokens[i].kind {
            Kind::Ident => {
                if i > 0 && is_punct(tokens, i - 1, b'.') {
                    if i > 1 {
                        chain[i] = chain[i - 2];
                        chain[i].plain &= tokens[i - 2].end == tokens[i - 1].start
                            && tokens[i - 1].end == tokens[i].start;
                    }
                } else if i == 0 || tokens[i - 1].kind != Kind::Kw(Kw::New) {
                    chain[i] = Chain {
                        first: i,
                        plain: true,
                    };
                }
            }
            Kind::Punct(b')') | Kind::Punct(b']') => {
                let open = pairs[i];
                if open != NONE && open > 0 {
                    chain[i].first = chain[open - 1].first;
                }
            }
            _ => {}
        }
        i += 1;
    }
    chain
}

/// После этих токенов начинается выражение, поэтому `Выполнить(` — имя функции,
/// а не оператор.
fn expects_expression(kind: Kind) -> bool {
    match kind {
        Kind::Punct(b) => !(b == b';' || b == b')' || b == b']' || b == b':'),
        Kind::Kw(kw) => {
            kw == Kw::If
                || kw == Kw::Elsif
                || kw == Kw::While
                || kw == Kw::In
                || kw == Kw::To
                || kw == Kw::And
                || kw == Kw::Or
                || kw == Kw::Not
                || kw == Kw::Await
                || kw == Kw::Procedure
                || kw == Kw::Function
                || kw == Kw::Raise
        }
        _ => false,
    }
}

fn is_execute(word: &str) -> bool {
    let lower = lower_key(word);
    lower.as_str() == "выполнить" || lower.as_str() == "execute"
}

/// `ОбщийМодуль("Имя")` или `А.ОбщийМодуль("Вид.Имя")` сразу перед точкой: такой
/// получатель сохраняется текстом. `from..=close` — токены получателя.
fn module_factory(source: &str, tokens: &[Token], from: usize, close: usize) -> Option<String> {
    if from == NONE
        || close < 3
        || !is_punct(tokens, close, b')')
        || tokens[close - 1].kind != Kind::Str
    {
        return None;
    }
    let name = close - 3;
    if !is_punct(tokens, close - 2, b'(') || tokens[name].kind != Kind::Ident || name < from {
        return None;
    }
    let name_text = token_text(source, tokens, name);
    let key = lower_key(name_text);
    if key.as_str() != "общиймодуль" && key.as_str() != "commonmodule" {
        return None;
    }
    // Комментарий внутри скобок меняет дерево оригинала, и имя уже не берётся.
    let literal = token_text(source, tokens, close - 1);
    let inside = slice(source, tokens[close - 2].end, tokens[close].start);
    if inside.trim() != literal || !is_module_literal(literal) {
        return None;
    }
    let mut out = String::new();
    if name != from {
        // Перед именем допустим ровно один квалификатор без точек.
        if name != from + 2 {
            return None;
        }
        out.push_str(token_text(source, tokens, from));
        out.push('.');
    }
    out.push_str(name_text);
    out.push('(');
    out.push_str(literal);
    out.push(')');
    Some(out)
}

/// `"Имя"` либо `"Вид.Имя"` из букв, цифр и `_`.
fn is_module_literal(literal: &str) -> bool {
    if literal.len() < 3 {
        return false;
    }
    let inner = slice(literal, 1, literal.len() - 1);
    let mut parts = 0;
    for part in inner.split('.') {
        parts += 1;
        if part.is_empty() {
            return false;
        }
        for c in part.chars() {
            if !(c.is_alphanumeric() || c == '_') {
                return false;
            }
        }
    }
    parts == 1 || parts == 2
}

/// Имя вызываемого: голое, `Квалификатор.Метод` либо `().Метод`.
fn callee_of(source: &str, tokens: &[Token], chain: &[Chain], index: usize) -> String {
    let method = token_text(source, tokens, index);
    if index < 2 || !is_punct(tokens, index - 1, b'.') {
        return String::from(method);
    }
    let last = index - 2;
    let from = chain[last].first;
    let mut out = String::new();
    if chain[last].plain {
        out.push_str(slice(source, tokens[from].start, tokens[last].end));
        out.push('.');
    } else {
        // Имена после выражения — свойства его значения: ни местной процедурой,
        // ни методом общего модуля такой вызов быть не может.
        out.push_str(RESULT_CALL_PREFIX);
        if let Some(factory) = module_factory(source, tokens, from, last) {
            out.push_str(factory.as_str());
            out.push('.');
        }
    }
    out.push_str(method);
    out
}

fn is_call(source: &str, tokens: &[Token], index: usize) -> bool {
    if tokens[index].kind != Kind::Ident || !is_punct(tokens, index + 1, b'(') {
        return false;
    }
    if index == 0 {
        return !is_execute(token_text(source, tokens, index));
    }
    let before = tokens[index - 1].kind;
    if before == Kind::Kw(Kw::New) {
        return false;
    }
    expects_expression(before) || !is_execute(token_text(source, tokens, index))
}

fn collect_calls(source: &str, tokens: &[Token], methods: &[Method], calls: &mut Vec<CallSpan>) {
    let pairs = match_brackets(tokens);
    let chain = chains(tokens, &pairs);
    let mut current = 0;
    let mut i = 0;
    while i < tokens.len() {
        while current < methods.len() && i >= methods[current].after {
            current += 1;
        }
        let inside = current < methods.len() && i >= methods[current].first;
        if inside && i == methods[current].name {
            // Собственный заголовок метода вызовов не содержит.
            i = methods[current].close + 1;
            continue;
        }
        if is_call(source, tokens, i) {
            let caller = if inside {
                token_text(source, tokens, methods[current].name)
            } else {
                "<module>"
            };
            calls.push(CallSpan {
                start: tokens[i].start,
                end: tokens[i].end,
                caller: String::from(owner_name(caller)),
                callee: callee_of(source, tokens, &chain, i),
            });
        }
        i += 1;
    }
}

// ── Переменные модуля ─────────────────────────────────────────────────────

/// `Перем А, Б Экспорт;` вне методов и вне `Если`/циклов.
fn collect_variables(
    source: &str,
    tokens: &[Token],
    methods: &[Method],
    lines: &LineIndex,
    result: &mut ParseResult,
) {
    let mut current = 0;
    let mut depth = 0;
    let mut i = 0;
    while i < tokens.len() {
        if current < methods.len() && i >= methods[current].first {
            i = i.max(methods[current].after);
            current += 1;
            continue;
        }
        match tokens[i].kind {
            Kind::Kw(Kw::If) | Kind::Kw(Kw::For) | Kind::Kw(Kw::While) | Kind::Kw(Kw::Try) => {
                depth += 1
            }
            Kind::Kw(Kw::EndIf) | Kind::Kw(Kw::EndDo) | Kind::Kw(Kw::EndTry) => {
                if depth > 0 {
                    depth -= 1;
                }
            }
            Kind::Kw(Kw::Var) => {
                if depth == 0 {
                    read_variables(source, tokens, i + 1, lines, result);
                }
            }
            _ => {}
        }
        i += 1;
    }
}

fn read_variables(
    source: &str,
    tokens: &[Token],
    from: usize,
    lines: &LineIndex,
    result: &mut ParseResult,
) {
    let mut names: Vec<usize> = Vec::new();
    let mut export = false;
    let mut i = from;
    while kind_at(tokens, i) == Kind::Ident {
        names.push(i);
        i += 1;
        export = kind_at(tokens, i) == Kind::Kw(Kw::Export);
        if export {
            i += 1;
        }
        if !is_punct(tokens, i, b',') {
            break;
        }
        // `Экспорт` перед запятой относится к одной переменной и в запись не идёт.
        export = false;
        i += 1;
    }
    for name in names {
        result.variables.push(ParsedVariable {
            name: String::from(token_text(source, tokens, name)),
            value: if export {
                Some(String::from("Экспорт"))
            } else {
                None
            },
            line: lines.line_of(tokens[name].start),
        });
    }
}

// ── Признак неполного разбора ─────────────────────────────────────────────

/// Объявления из текста, не попавшие в результат: имя не прочлось (`Процедура
/// Если()`). `line` — строка первого из них. Пусто — разбор полон.
fn lost_declarations(
    source: &str,
    tokens: &[Token],
    lines: &LineIndex,
    result: &ParseResult,
) -> Option<ParseIncomplete> {
    let mut known: Vec<String> = Vec::new();
    for function in &result.functions {
        known.push(lower_key(function.name.as_str()));
    }
    known.sort();
    // Потерянные имена и номера их заголовков; повторы убираются после сортировки.
    let mut found: Vec<(String, usize)> = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        if is_header(tokens[i].kind) {
            if let Some(name) = declared_name(source, tokens, i, lines) {
                let key = lower_key(name);
                if known.binary_search(&key).is_err() {
                    found.push((key, i));
                }
            }
        }
        i += 1;
    }
    found.sort();
    let mut order: Vec<usize> = Vec::new();
    let mut k = 0;
    while k < found.len() {
        if k == 0 || found[k - 1].0 != found[k].0 {
            order.push(found[k].1);
        }
        k += 1;
    }
    order.sort();
    if order.is_empty() {
        return None;
    }
    let mut missing: Vec<String> = Vec::new();
    for at in &order {
        if let Some(name) = declared_name(source, tokens, *at, lines) {
            missing.push(String::from(name));
        }
    }
    Some(ParseIncomplete {
        reason: String::from(LOST_REASON),
        line: Some(lines.line_of(tokens[order[0]].start)),
        missing,
    })
}

/// Имя из заголовка, с которого начинается строка и который открывает скобку на
/// этой же строке.
fn declared_name<'a>(
    source: &'a str,
    tokens: &[Token],
    at: usize,
    lines: &LineIndex,
) -> Option<&'a str> {
    let line = lines.line_of(tokens[at].start);
    let mut first = at;
    if first > 0
        && tokens[first - 1].kind == Kind::Kw(Kw::Async)
        && lines.line_of(tokens[first - 1].start) == line
    {
        first -= 1;
    }
    if first > 0 && lines.line_of(tokens[first - 1].end) == line {
        return None;
    }
    let mut open = at + 1;
    while open < tokens.len() && !is_punct(tokens, open, b'(') {
        if lines.line_of(tokens[open].start) != line {
            return None;
        }
        open += 1;
    }
    if open >= tokens.len() || lines.line_of(tokens[open].start) != line {
        return None;
    }
    let name = slice(source, tokens[at].end, tokens[open].start).trim();
    if name.is_empty() || name.contains(char::is_whitespace) {
        return None;
    }
    Some(name)
}
