//! Блоки модуля BSL (циклы, `Попытка`, `Если`), вызовы с контекстом и объявленные
//! переменные — то, чего нет в индексе и что считается по тексту на месте.

use ci_base::lines::LineIndex;
use ci_base::types::ParsedCall;
use ci_lang_c::bsl::lexer::{Kind, Kw, Token, lower_key, tokenize};

/// Вызыватель у кода вне процедур.
pub const MODULE_BODY: &str = "<module>";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockKind {
    Loop,
    Try,
    If,
}

impl BlockKind {
    pub fn as_str(self) -> &'static str {
        match self {
            BlockKind::Loop => "loop",
            BlockKind::Try => "try",
            BlockKind::If => "if",
        }
    }
}

/// Строки считаются от 1, обе границы входят в блок.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub kind: BlockKind,
    pub line_start: usize,
    pub line_end: usize,
    /// 0 — блок не вложен в другой.
    pub depth: usize,
    /// Номера первого и последнего токена.
    from: usize,
    to: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallSite {
    pub caller: String,
    pub callee: String,
    pub line: usize,
    pub in_loop: bool,
    pub in_exception: bool,
    pub depth: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variable {
    /// Процедура-владелец либо [`MODULE_BODY`].
    pub caller: String,
    pub name: String,
    pub line: usize,
}

#[derive(Debug, Clone, Default)]
pub struct Structure {
    pub blocks: Vec<Block>,
    pub calls: Vec<CallSite>,
    pub variables: Vec<Variable>,
}

impl Structure {
    /// Строка в цикле, в `Попытке` и как глубоко вложена.
    pub fn context_at(&self, line: usize) -> (bool, bool, usize) {
        let mut in_loop = false;
        let mut in_exception = false;
        let mut depth = 0;
        for block in &self.blocks {
            if block.line_start <= line && line <= block.line_end {
                in_loop = in_loop || block.kind == BlockKind::Loop;
                in_exception = in_exception || block.kind == BlockKind::Try;
                depth = depth.max(block.depth + 1);
            }
        }
        (in_loop, in_exception, depth)
    }
}

/// Глубже оригинал не считает: у него это байт.
const MAX_BLOCK_DEPTH: usize = 255;

/// Разобрать текст модуля. `calls` — его вызовы из индекса в порядке текста.
pub fn parse(source: &str, calls: &[ParsedCall]) -> Structure {
    if ci_base::types::looks_binary(source.as_bytes()) {
        return Structure::default();
    }
    let stripped = strip_extension_directives(source);
    let tokens = tokenize(stripped.as_str()).tokens;
    let lines = LineIndex::new(source);
    let mut out = Structure::default();
    find_blocks(&tokens, &lines, &mut out.blocks);
    find_variables(source, &tokens, &lines, &mut out.variables);
    out.calls = place_calls(source, &tokens, &lines, &out.blocks, calls);
    out.blocks
        .sort_by(|a, b| (a.line_start, a.line_end).cmp(&(b.line_start, b.line_end)));
    out.calls.sort_by(|a, b| a.line.cmp(&b.line));
    out
}

// ── Маркеры расширений ────────────────────────────────────────────────────

fn starts_with_any(text: &str, words: &[&str]) -> bool {
    for word in words {
        if text.starts_with(*word) {
            return true;
        }
    }
    false
}

/// Начало директивы строки: `#  Удаление` → `удаление`. Пусто — это не директива.
fn directive(line: &str) -> String {
    match line.trim_start().strip_prefix('#') {
        Some(rest) => {
            let rest = rest.trim_start_matches([' ', '\t']);
            lower_key(crate::names::take_chars(rest, 16))
        }
        None => String::new(),
    }
}

/// Первая строка модуля — маркер расширения.
pub fn begins_with_marker(source: &str) -> bool {
    let word = match source.lines().next() {
        Some(line) => directive(line),
        None => return false,
    };
    starts_with_any(word.as_str(), &["удаление", "delete", "вставка", "insert"])
}

/// Затереть пробелами маркеры `#Вставка`/`#Удаление` и удаляемые строки. Позиции
/// остального текста не меняются.
fn strip_extension_directives(source: &str) -> String {
    let mut out: Vec<u8> = Vec::with_capacity(source.len());
    let mut in_deleted = false;
    for line in source.split_inclusive('\n') {
        let word = directive(line);
        let starts = starts_with_any(word.as_str(), &["удаление", "delete"]);
        let ends = starts_with_any(word.as_str(), &["конецудаления", "enddelete"]);
        let inserts = ["вставка", "конецвставки", "insert", "endinsert"];
        in_deleted = in_deleted || starts;
        let wipe = in_deleted || ends || starts_with_any(word.as_str(), &inserts);
        for &byte in line.as_bytes() {
            let keep = !wipe || byte == b'\t' || byte == b'\n' || byte == b'\r';
            out.push(if keep { byte } else { b' ' });
        }
        in_deleted = in_deleted && !ends;
    }
    match String::from_utf8(out) {
        Ok(text) => text,
        Err(_) => source.to_string(),
    }
}

// ── Блоки ─────────────────────────────────────────────────────────────────

fn opens(kind: Kind) -> Option<BlockKind> {
    match kind {
        Kind::Kw(Kw::For) | Kind::Kw(Kw::While) => Some(BlockKind::Loop),
        Kind::Kw(Kw::Try) => Some(BlockKind::Try),
        Kind::Kw(Kw::If) => Some(BlockKind::If),
        _ => None,
    }
}

fn closes(kind: Kind) -> Option<BlockKind> {
    match kind {
        Kind::Kw(Kw::EndDo) => Some(BlockKind::Loop),
        Kind::Kw(Kw::EndTry) => Some(BlockKind::Try),
        Kind::Kw(Kw::EndIf) => Some(BlockKind::If),
        _ => None,
    }
}

fn is_method_border(kind: Kind) -> bool {
    match kind {
        Kind::Kw(Kw::Procedure)
        | Kind::Kw(Kw::Function)
        | Kind::Kw(Kw::EndProcedure)
        | Kind::Kw(Kw::EndFunction) => true,
        _ => false,
    }
}

fn find_blocks(tokens: &[Token], lines: &LineIndex, out: &mut Vec<Block>) {
    // Открытые блоки: вид и номер токена. Незакрытый блок в ответ не попадает и
    // глубину вложенных не увеличивает.
    let mut open: Vec<(BlockKind, usize)> = Vec::new();
    let mut at = 0;
    while at < tokens.len() {
        let kind = tokens[at].kind;
        if is_method_border(kind) {
            open.clear();
        } else if let Some(block) = opens(kind) {
            open.push((block, at));
        } else if let Some(block) = closes(kind) {
            let mut level = open.len();
            while level > 0 && open[level - 1].0 != block {
                level -= 1;
            }
            if level > 0 {
                let from = open[level - 1].1;
                open.truncate(level - 1);
                out.push(Block {
                    kind: block,
                    line_start: lines.line_of(tokens[from].start),
                    line_end: lines.line_of(tokens[at].end),
                    depth: 0,
                    from,
                    to: at,
                });
            }
        }
        at += 1;
    }
    // Глубина — число блоков вокруг. По началу внешний всегда раньше вложенного.
    out.sort_by(|a, b| a.from.cmp(&b.from));
    let mut around: Vec<usize> = Vec::new();
    for block in out.iter_mut() {
        while let Some(&end) = around.last() {
            if end > block.from {
                break;
            }
            around.pop();
        }
        block.depth = around.len().min(MAX_BLOCK_DEPTH);
        around.push(block.to);
    }
}

// ── Переменные ────────────────────────────────────────────────────────────

fn token_text<'a>(source: &'a str, token: &Token) -> &'a str {
    source.get(token.start..token.end).unwrap_or("")
}

fn find_variables(source: &str, tokens: &[Token], lines: &LineIndex, out: &mut Vec<Variable>) {
    let mut caller = MODULE_BODY;
    let mut at = 0;
    while at < tokens.len() {
        match tokens[at].kind {
            Kind::Kw(Kw::Procedure) | Kind::Kw(Kw::Function) => {
                caller = match tokens.get(at + 1) {
                    Some(name) if name.kind == Kind::Ident => token_text(source, name),
                    _ => MODULE_BODY,
                };
            }
            Kind::Kw(Kw::EndProcedure) | Kind::Kw(Kw::EndFunction) => caller = MODULE_BODY,
            Kind::Kw(Kw::Var) => {
                at += 1;
                while at < tokens.len() && tokens[at].kind == Kind::Ident {
                    out.push(Variable {
                        caller: caller.to_string(),
                        name: token_text(source, &tokens[at]).to_string(),
                        line: lines.line_of(tokens[at].start),
                    });
                    at += 1;
                    if at < tokens.len() && tokens[at].kind == Kind::Kw(Kw::Export) {
                        at += 1;
                    }
                    if at >= tokens.len() || tokens[at].kind != Kind::Punct(b',') {
                        break;
                    }
                    at += 1;
                }
                continue;
            }
            _ => {}
        }
        at += 1;
    }
}

// ── Вызовы ────────────────────────────────────────────────────────────────

/// Блоки, внутри которых стоят токены: перебирается по возрастанию токена.
struct Around<'a> {
    /// По возрастанию начала.
    blocks: &'a [Block],
    next: usize,
    open: Vec<usize>,
}

impl Around<'_> {
    fn move_to(&mut self, token: usize) {
        while self.next < self.blocks.len() && self.blocks[self.next].from < token {
            self.open.push(self.next);
            self.next += 1;
        }
        // Блоки вложены друг в друга, но закрытый внешний мог остаться под новым.
        let blocks = self.blocks;
        self.open.retain(|at| blocks[*at].to > token);
    }

    fn has(&self, kind: BlockKind) -> bool {
        for at in &self.open {
            if self.blocks[*at].kind == kind {
                return true;
            }
        }
        false
    }
}

/// Привязать вызовы индекса к местам в тексте: у них есть строка и имя, а блоки
/// на одной строке различает только место.
fn place_calls(
    source: &str,
    tokens: &[Token],
    lines: &LineIndex,
    blocks: &[Block],
    calls: &[ParsedCall],
) -> Vec<CallSite> {
    let mut around = Around {
        blocks,
        next: 0,
        open: Vec::new(),
    };
    let mut out = Vec::with_capacity(calls.len());
    let mut at = 0;
    for call in calls {
        let method = match call.callee.rsplit_once('.') {
            Some((_, method)) => method,
            None => call.callee.as_str(),
        };
        // Пропущенный вызов не сдвигает место: следующий ищется оттуда же.
        let mut found = at;
        let mut line = 0;
        while found < tokens.len() {
            let is_name = tokens[found].kind == Kind::Ident
                && match tokens.get(found + 1) {
                    Some(next) => next.kind == Kind::Punct(b'('),
                    None => false,
                };
            if is_name {
                line = lines.line_of(tokens[found].start);
                if line > call.line
                    || (line == call.line && token_text(source, &tokens[found]) == method)
                {
                    break;
                }
            }
            found += 1;
        }
        if found < tokens.len() && line == call.line {
            around.move_to(found);
            at = found + 1;
        }
        out.push(CallSite {
            caller: call.caller.clone(),
            callee: call.callee.clone(),
            line: call.line,
            in_loop: around.has(BlockKind::Loop),
            in_exception: around.has(BlockKind::Try),
            depth: around.open.len().min(MAX_BLOCK_DEPTH),
        });
    }
    out
}
