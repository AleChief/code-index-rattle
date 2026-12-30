//! Обращения к объектам метаданных в тексте запроса 1С.
//!
//! Путь, чьё первое слово объявлено псевдонимом таблицы (`… КАК Документ`), — поле
//! псевдонима, а не объект, если он стоит не там, где называют источник. Псевдоним
//! виден в своей области (запрос пакета, часть `ОБЪЕДИНИТЬ`, подзапрос) и вложенных.

use crate::code_usages::{Usage, make_usage};
use crate::meta_forms::{MetaMaps, contains};
use crate::names::{is_word, lower, slice};
use crate::scan::{char_at, path_triples, word_end};
use std::collections::HashSet;

/// Виртуальные таблицы платформы: третье слово пути, которое не член объекта.
pub const QUERY_VIRTUAL_TABLES: &[&str] = &[
    "Остатки",
    "Обороты",
    "ОстаткиИОбороты",
    "СрезПоследних",
    "СрезПервых",
    "ДвиженияСубконто",
    "ДвиженияССубконто",
    "ОборотыДтКт",
    "Изменения",
    "Balance",
    "Turnovers",
    "BalanceAndTurnovers",
    "SliceLast",
    "SliceFirst",
    "RecordsWithExtDimensions",
    "DrCrTurnovers",
    "Changes",
];

/// После этих слов стоит имя таблицы или типа.
const SOURCE_WORDS: &[&str] = &[
    "из",
    "from",
    "соединение",
    "join",
    "ссылка",
    "refs",
    "как",
    "as",
    "изменения",
    "update",
];

/// Кончают перечень таблиц.
const CLAUSE_END: &[&str] = &[
    "выбрать",
    "select",
    "где",
    "where",
    "сгруппировать",
    "group",
    "имеющие",
    "having",
    "упорядочить",
    "order",
    "индексировать",
    "index",
    "итоги",
    "totals",
    "по",
    "on",
    "поместить",
    "into",
];

/// Слово или одиночный символ.
struct Token {
    /// Пусто у символа.
    word: String,
    low: String,
    symbol: char,
    start: usize,
    end: usize,
    line: usize,
}

impl Token {
    fn is_word(&self) -> bool {
        !self.word.is_empty()
    }
}

/// Путь или кусок текста с его местом.
struct Found {
    start: usize,
    line: usize,
    first: String,
    second: String,
    third: Option<String>,
}

/// Кусок комментария или литерала в пределах одной строки.
struct Side {
    start: usize,
    line: usize,
    text: String,
}

/// Обращения из текста запроса; строки считаются от начала текста.
pub fn extract_query_usages(maps: &MetaMaps, text: &str) -> Vec<Usage> {
    let mut sides = Vec::new();
    let tokens = tokenize(text, &mut sides);
    let mut found = query_paths(&tokens);
    for side in sides {
        for path in path_triples(side.text.as_str()) {
            found.push(Found {
                start: side.start,
                line: side.line,
                first: path.first,
                second: path.second,
                third: path.third,
            });
        }
    }
    found.sort_by(|a, b| a.start.cmp(&b.start));
    let mut out = Vec::new();
    for path in found {
        if let Some(canonical) = maps.singulars.get(lower(path.first.as_str()).as_str()) {
            let member = match path.third {
                Some(name) if is_virtual_table(name.as_str()) => None,
                other => other,
            };
            out.push(make_usage(
                canonical,
                &path.second,
                member,
                "query",
                path.line,
            ));
        }
    }
    out
}

fn is_virtual_table(name: &str) -> bool {
    let low = lower(name);
    for table in QUERY_VIRTUAL_TABLES {
        if lower(table) == low {
            return true;
        }
    }
    false
}

fn tokenize(text: &str, sides: &mut Vec<Side>) -> Vec<Token> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut line = 1;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let start = i;
        if c == '\n' {
            line += 1;
            i += 1;
        } else if c.is_whitespace() {
            i += 1;
        } else if c == '/' && char_at(&chars, i + 1) == '/' {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            push_side(sides, &chars, start, i, line);
        } else if c == '"' {
            i = literal(&chars, start + 1, &mut line, sides);
        } else {
            let is_word = is_word(c);
            i = if is_word { word_end(&chars, i) } else { i + 1 };
            let word = if is_word {
                slice(&chars, start, i)
            } else {
                String::new()
            };
            tokens.push(Token {
                low: lower(word.as_str()),
                word,
                symbol: c,
                start,
                end: i,
                line,
            });
        }
    }
    tokens
}

fn push_side(sides: &mut Vec<Side>, chars: &[char], start: usize, end: usize, line: usize) {
    if end > start {
        sides.push(Side {
            start,
            line,
            text: slice(chars, start, end),
        });
    }
}

/// Литерал запроса с места после кавычки; возвращает место за ним.
fn literal(chars: &[char], from: usize, line: &mut usize, sides: &mut Vec<Side>) -> usize {
    let mut start = from;
    let mut i = from;
    while i < chars.len() {
        if chars[i] == '"' {
            if char_at(chars, i + 1) != '"' {
                push_side(sides, chars, start, i, *line);
                return i + 1;
            }
            i += 1;
        } else if chars[i] == '\n' {
            push_side(sides, chars, start, i, *line);
            *line += 1;
            start = i + 1;
        }
        i += 1;
    }
    push_side(sides, chars, start, chars.len(), *line);
    chars.len()
}

struct Scope {
    parent: Option<usize>,
    aliases: HashSet<String>,
    /// Идёт перечень таблиц: запятая открывает следующий источник.
    table_list: bool,
    /// Открытые скобки, не являющиеся подзапросом.
    parens: usize,
}

struct Scopes {
    scopes: Vec<Scope>,
    stack: Vec<usize>,
    /// Для каждой открытой скобки: подзапрос ли это.
    parens: Vec<bool>,
}

impl Scopes {
    fn add(&mut self, parent: Option<usize>) -> usize {
        self.scopes.push(Scope {
            parent,
            aliases: HashSet::new(),
            table_list: false,
            parens: 0,
        });
        self.scopes.len() - 1
    }

    fn current(&self) -> usize {
        match self.stack.last() {
            Some(&scope) => scope,
            None => 0,
        }
    }

    /// Слово на верхнем уровне области.
    fn word(&mut self, low: &str) {
        let at = self.current();
        if self.scopes[at].parens > 0 {
            return;
        }
        match low {
            "из" | "from" | "изменения" | "update" => self.scopes[at].table_list = true,
            "объединить" | "union" => {
                let parent = self.scopes[at].parent;
                let next = self.add(parent);
                self.stack.pop();
                self.stack.push(next);
            }
            _ => {
                if contains(CLAUSE_END, low) {
                    self.scopes[at].table_list = false;
                }
            }
        }
    }

    fn open(&mut self, subquery: bool) {
        let at = self.current();
        self.parens.push(subquery);
        if subquery {
            let next = self.add(Some(at));
            self.stack.push(next);
        } else {
            self.scopes[at].parens += 1;
        }
    }

    fn close(&mut self) {
        let at = self.current();
        match self.parens.pop() {
            Some(true) => {
                if self.stack.len() > 1 {
                    self.stack.pop();
                }
            }
            Some(false) => self.scopes[at].parens = self.scopes[at].parens.saturating_sub(1),
            None => {}
        }
    }

    /// `;` — новый запрос пакета.
    fn next_query(&mut self) {
        let next = self.add(None);
        self.stack.clear();
        self.stack.push(next);
        self.parens.clear();
    }

    fn is_alias(&self, scope: usize, name: &str) -> bool {
        let mut current = Some(scope);
        while let Some(at) = current {
            if self.scopes[at].aliases.contains(name) {
                return true;
            }
            current = self.scopes[at].parent;
        }
        false
    }
}

fn is_symbol(tokens: &[Token], at: usize, symbol: char) -> bool {
    match tokens.get(at) {
        Some(token) => !token.is_word() && token.symbol == symbol,
        None => false,
    }
}

fn low_at(tokens: &[Token], at: usize) -> &str {
    match tokens.get(at) {
        Some(token) => token.low.as_str(),
        None => "",
    }
}

/// Слово после лексемы `prev` называет источник или тип.
fn is_source(tokens: &[Token], prev: usize, scope: &Scope) -> bool {
    if tokens[prev].is_word() {
        return contains(SOURCE_WORDS, low_at(tokens, prev));
    }
    if tokens[prev].symbol == ',' {
        return scope.table_list && scope.parens == 0;
    }
    if tokens[prev].symbol == '(' && prev > 0 {
        return match low_at(tokens, prev - 1) {
            "тип" | "type" | "значение" | "value" => true,
            _ => false,
        };
    }
    false
}

/// Пути запроса, кроме полей псевдонимов.
fn query_paths(tokens: &[Token]) -> Vec<Found> {
    let mut scopes = Scopes {
        scopes: Vec::new(),
        stack: vec![0],
        parens: Vec::new(),
    };
    scopes.add(None);
    let mut token_scope = Vec::with_capacity(tokens.len());
    let mut source = Vec::with_capacity(tokens.len());
    // Фигурные скобки компоновки данных прозрачны.
    let mut prev: Option<usize> = None;
    let mut i = 0;
    while i < tokens.len() {
        let scope = scopes.current();
        token_scope.push(scope);
        source.push(false);
        let token = &tokens[i];
        if token.is_word() {
            if let Some(prev) = prev {
                source[i] = is_source(tokens, prev, &scopes.scopes[scope]);
                let after_as = low_at(tokens, prev) == "как" || low_at(tokens, prev) == "as";
                // `КАК Документ.Заказ` и `КАК СТРОКА(10)` — приведение типа.
                if after_as && !is_symbol(tokens, i + 1, '.') && !is_symbol(tokens, i + 1, '(') {
                    scopes.scopes[scope].aliases.insert(token.low.clone());
                }
            }
            scopes.word(token.low.as_str());
        } else {
            match token.symbol {
                '{' | '}' => {
                    i += 1;
                    continue;
                }
                '(' => {
                    let next = low_at(tokens, i + 1);
                    scopes.open(next == "выбрать" || next == "select");
                }
                ')' => scopes.close(),
                ';' => scopes.next_query(),
                _ => {}
            }
        }
        prev = Some(i);
        i += 1;
    }
    collect_paths(tokens, &scopes, &token_scope, &source)
}

/// `symbol` стоит вплотную перед лексемой `at`.
fn is_before(tokens: &[Token], at: usize, symbol: char) -> bool {
    at > 0 && is_symbol(tokens, at - 1, symbol) && tokens[at - 1].end == tokens[at].start
}

/// Слово через точку вплотную к лексеме `at`.
fn dotted_word(tokens: &[Token], at: usize) -> Option<&Token> {
    if !is_symbol(tokens, at + 1, '.') || tokens[at].end != tokens[at + 1].start {
        return None;
    }
    let next = tokens.get(at + 2)?;
    if next.is_word() && next.start == tokens[at + 1].end {
        Some(next)
    } else {
        None
    }
}

fn collect_paths(
    tokens: &[Token],
    scopes: &Scopes,
    token_scope: &[usize],
    source: &[bool],
) -> Vec<Found> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let first = &tokens[i];
        let second = match dotted_word(tokens, i) {
            Some(second) if first.is_word() => second,
            _ => {
                i += 1;
                continue;
            }
        };
        let third = dotted_word(tokens, i + 2);
        let field = !source[i] && scopes.is_alias(token_scope[i], first.low.as_str());
        if !is_before(tokens, i, '.') && !is_before(tokens, i, '&') && !field {
            out.push(Found {
                start: first.start,
                line: first.line,
                first: first.word.clone(),
                second: second.word.clone(),
                third: match third {
                    Some(token) => Some(token.word.clone()),
                    None => None,
                },
            });
        }
        i += if third.is_some() { 5 } else { 3 };
    }
    out
}
