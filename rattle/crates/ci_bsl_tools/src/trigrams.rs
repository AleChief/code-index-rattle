//! Поиск по тройкам символов с языком запросов FTS5 и ранжированием BM25: замена
//! таблицы `fts5(terms, tokenize='trigram')` оригинала.
//!
//! Строка находится по подстроке от трёх символов без учёта регистра. Запрос понимает
//! `AND`, `OR`, `NOT`, скобки, `"фразы"`, `+`, `*`, `^`, `NEAR(…)` и `terms:`.

use ci_bsl_store::{Tables, fold};
use std::collections::HashMap;

/// Единственная колонка таблицы.
const COLUMN: &str = "terms";
/// Предел высоты дерева запроса в SQLite.
const MAX_HEIGHT: usize = 256;
const TOO_DEEP: &str = "fts5 expression tree is too large (maximum depth 256)";
/// Предел вложенности скобок: глубже переполняется стек разбора SQLite.
const MAX_NESTING: usize = 97;
const DEFAULT_DISTANCE: usize = 10;

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Open,
    Close,
    OpenSet,
    CloseSet,
    Colon,
    Comma,
    Plus,
    Star,
    Minus,
    Caret,
    And,
    Or,
    Not,
    /// Текст и признак кавычек.
    Text(String, bool),
    /// Дальше текст не читается; внутри — сообщение SQLite.
    Bad(String),
}

/// Лексема, как её называет сообщение SQLite; конец запроса — пустая строка.
fn shown(token: Option<&Token>) -> String {
    let text = match token {
        None | Some(Token::Bad(_)) => "",
        Some(Token::Open) => "(",
        Some(Token::Close) => ")",
        Some(Token::OpenSet) => "{",
        Some(Token::CloseSet) => "}",
        Some(Token::Colon) => ":",
        Some(Token::Comma) => ",",
        Some(Token::Plus) => "+",
        Some(Token::Star) => "*",
        Some(Token::Minus) => "-",
        Some(Token::Caret) => "^",
        Some(Token::And) => "AND",
        Some(Token::Or) => "OR",
        Some(Token::Not) => "NOT",
        Some(Token::Text(text, true)) => return format!("\"{}\"", text.replace('"', "\"\"")),
        Some(Token::Text(text, false)) => text.as_str(),
    };
    text.to_string()
}

fn syntax_error(near: &str) -> String {
    format!("fts5: syntax error near \"{near}\"")
}

/// Фраза — тройки подряд; `склад` — `скл`, `кла`, `лад`.
#[derive(Debug, Clone, Default)]
struct Phrase {
    trigrams: Vec<[char; 3]>,
    /// Те же тройки строками: по ним отсеиваются неподходящие тексты.
    needles: Vec<String>,
    /// `^фраза`: только с начала строки.
    first: bool,
}

#[derive(Debug, Clone)]
enum Node {
    /// Не совпадает ни с чем: фраза короче трёх символов или исключённая колонка.
    Nothing,
    /// Номера фраз и расстояние между ними.
    Phrases(Vec<usize>, usize),
    And(Vec<Tree>),
    Or(Vec<Tree>),
    Not(Box<Tree>, Box<Tree>),
}

#[derive(Debug, Clone)]
struct Tree {
    node: Node,
    height: usize,
}

/// Разобранный запрос.
#[derive(Debug, Clone)]
pub struct Query {
    phrases: Vec<Phrase>,
    root: Tree,
}

// ── Лексемы ───────────────────────────────────────────────────────────────

fn is_bareword(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '\u{1a}' || !c.is_ascii()
}

/// Строка в кавычках с места `at` (сразу после открывающей) и место за ней.
fn quoted(chars: &[char], mut at: usize) -> Option<(String, usize)> {
    let mut out = String::new();
    while at < chars.len() {
        if chars[at] != '"' {
            out.push(chars[at]);
            at += 1;
        } else if chars.get(at + 1) == Some(&'"') {
            out.push('"');
            at += 2;
        } else {
            return Some((out, at + 1));
        }
    }
    None
}

/// Лексемы запроса. Непонятное место становится последней лексемой `Bad`: ошибка
/// грамматики перед ним важнее.
fn tokenize(query: &str) -> Vec<Token> {
    let mut chars: Vec<char> = Vec::new();
    for c in query.chars() {
        // Для SQLite текст кончается на нулевом байте.
        if c == '\0' {
            break;
        }
        chars.push(c);
    }
    let mut out = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        let sign = match c {
            ' ' | '\t' | '\n' | '\r' => {
                at += 1;
                continue;
            }
            '"' => {
                match quoted(&chars, at + 1) {
                    Some((text, end)) => {
                        out.push(Token::Text(text, true));
                        at = end;
                        continue;
                    }
                    None => {
                        out.push(Token::Bad("unterminated string".to_string()));
                        return out;
                    }
                };
            }
            '(' => Token::Open,
            ')' => Token::Close,
            '{' => Token::OpenSet,
            '}' => Token::CloseSet,
            ':' => Token::Colon,
            ',' => Token::Comma,
            '+' => Token::Plus,
            '*' => Token::Star,
            '-' => Token::Minus,
            '^' => Token::Caret,
            _ => {
                let mut word = String::new();
                while at < chars.len() && is_bareword(chars[at]) {
                    word.push(chars[at]);
                    at += 1;
                }
                out.push(match word.as_str() {
                    "" => {
                        let near = chars[at].to_string();
                        out.push(Token::Bad(syntax_error(near.as_str())));
                        return out;
                    }
                    "AND" => Token::And,
                    "OR" => Token::Or,
                    "NOT" => Token::Not,
                    _ => Token::Text(word, false),
                });
                continue;
            }
        };
        out.push(sign);
        at += 1;
    }
    out
}

// ── Тройки ────────────────────────────────────────────────────────────────

fn add_trigrams(phrase: &mut Phrase, text: &str) {
    let mut chars: Vec<char> = Vec::new();
    for c in text.chars() {
        chars.push(fold(c));
    }
    for window in chars.windows(3) {
        phrase.trigrams.push([window[0], window[1], window[2]]);
        phrase.needles.push(window.iter().collect());
    }
}

// ── Разбор ────────────────────────────────────────────────────────────────

struct Parser {
    tokens: Vec<Token>,
    at: usize,
    phrases: Vec<Phrase>,
    /// Ошибка не на текущей лексеме.
    error: Option<String>,
}

impl Parser {
    /// Ошибка, которую SQLite замечает, прочитав следующую лексему.
    fn fail<T>(&mut self, message: String) -> Option<T> {
        if self.error.is_none() {
            self.error = Some(match self.tokens.get(self.at) {
                Some(Token::Bad(message)) => message.clone(),
                _ => message,
            });
        }
        None
    }

    /// Сообщение о неудачном разборе: своё либо о лексеме, на которой он встал.
    fn message(self) -> String {
        if let Some(message) = self.error {
            return message;
        }
        match self.tokens.get(self.at) {
            Some(Token::Bad(message)) => message.clone(),
            token => syntax_error(shown(token).as_str()),
        }
    }

    fn is_at(&self, token: Token) -> bool {
        self.tokens.get(self.at) == Some(&token)
    }

    fn take(&mut self, token: Token) -> Option<()> {
        if !self.is_at(token) {
            return None;
        }
        self.at += 1;
        Some(())
    }

    fn take_text(&mut self) -> Option<(String, bool)> {
        match self.tokens.get(self.at) {
            Some(Token::Text(text, quoted)) => {
                let out = (text.clone(), *quoted);
                self.at += 1;
                Some(out)
            }
            _ => None,
        }
    }

    fn any_of(&mut self, nesting: usize) -> Option<Tree> {
        let mut left = self.all_of(nesting)?;
        while self.is_at(Token::Or) {
            self.at += 1;
            let right = self.all_of(nesting)?;
            left = match join(left, right, false) {
                Some(tree) => tree,
                None => return self.fail(TOO_DEEP.to_string()),
            };
        }
        Some(left)
    }

    fn all_of(&mut self, nesting: usize) -> Option<Tree> {
        let mut left = self.without(nesting)?;
        while self.is_at(Token::And) {
            self.at += 1;
            let right = self.without(nesting)?;
            left = match join(left, right, true) {
                Some(tree) => tree,
                None => return self.fail(TOO_DEEP.to_string()),
            };
        }
        Some(left)
    }

    fn without(&mut self, nesting: usize) -> Option<Tree> {
        let mut left = self.operand(nesting)?;
        while self.is_at(Token::Not) {
            self.at += 1;
            let right = self.operand(nesting)?;
            let height = left.height.max(right.height) + 1;
            if height > MAX_HEIGHT {
                return self.fail(TOO_DEEP.to_string());
            }
            left = Tree {
                node: Node::Not(Box::new(left), Box::new(right)),
                height,
            };
        }
        Some(left)
    }

    fn operand(&mut self, nesting: usize) -> Option<Tree> {
        if self.is_at(Token::Open) {
            return self.group(nesting);
        }
        let colset = self.colset()?;
        if colset.is_some() && self.is_at(Token::Open) {
            let tree = self.group(nesting)?;
            return Some(if colset == Some(true) {
                tree
            } else {
                leaf(Node::Nothing)
            });
        }
        let first = self.nearset()?;
        let mut parts = Vec::new();
        push_part(&mut parts, first, colset);
        // Соседние фразы без оператора связаны через «и».
        loop {
            match self.tokens.get(self.at) {
                Some(Token::Text(..) | Token::Caret | Token::OpenSet | Token::Minus) => {}
                _ => break,
            }
            let colset = self.colset()?;
            let next = self.nearset()?;
            push_part(&mut parts, next, colset);
        }
        // Короткие фразы из такого перечня выпадают, если есть хоть одна длинная.
        let mut kept = Vec::new();
        for part in parts {
            match part.node {
                Node::Nothing => {}
                _ => kept.push(part),
            }
        }
        match kept.len() {
            0 => Some(leaf(Node::Nothing)),
            1 => kept.pop(),
            _ => Some(Tree {
                node: Node::And(kept),
                height: 1,
            }),
        }
    }

    fn group(&mut self, nesting: usize) -> Option<Tree> {
        if nesting >= MAX_NESTING {
            return self.fail("fts5: parser stack overflow".to_string());
        }
        self.take(Token::Open)?;
        let tree = self.any_of(nesting + 1)?;
        self.take(Token::Close)?;
        Some(tree)
    }

    /// `terms:`, `{terms}:`, `-terms:`. `None` внутри — отбора по колонке нет, иначе
    /// признак, попадает ли в него `terms`. Снаружи `None` — ошибка.
    fn colset(&mut self) -> Option<Option<bool>> {
        let start = self.at;
        let inverted = self.is_at(Token::Minus);
        if inverted {
            self.at += 1;
        }
        if self.is_at(Token::OpenSet) {
            self.at += 1;
            let mut names = 0;
            while !self.is_at(Token::CloseSet) {
                self.column()?;
                names += 1;
            }
            if names == 0 {
                return None;
            }
            self.at += 1;
        } else {
            let is_column = match self.tokens.get(self.at) {
                Some(Token::Text(..)) => self.tokens.get(self.at + 1) == Some(&Token::Colon),
                _ => false,
            };
            if !is_column {
                if inverted {
                    // После минуса ждали имя колонки и двоеточие: незнакомое имя SQLite
                    // называет раньше, чем замечает, что двоеточия нет.
                    self.column()?;
                    return None;
                }
                self.at = start;
                return Some(None);
            }
            self.column()?;
        }
        self.take(Token::Colon)?;
        Some(Some(!inverted))
    }

    fn column(&mut self) -> Option<()> {
        let (name, _) = self.take_text()?;
        if name.eq_ignore_ascii_case(COLUMN) {
            Some(())
        } else {
            self.fail(format!("no such column: {name}"))
        }
    }

    fn nearset(&mut self) -> Option<Node> {
        if self.is_at(Token::Caret) {
            self.at += 1;
            let mut phrase = self.phrase()?;
            phrase.first = true;
            return Some(self.keep(vec![phrase], DEFAULT_DISTANCE));
        }
        if self.tokens.get(self.at + 1) != Some(&Token::Open) {
            let phrase = self.phrase()?;
            return Some(self.keep(vec![phrase], DEFAULT_DISTANCE));
        }
        let name = shown(self.tokens.get(self.at));
        self.take_text()?;
        let is_near = name == "NEAR";
        self.take(Token::Open)?;
        let mut phrases = vec![self.phrase()?];
        while let Some(Token::Text(..)) = self.tokens.get(self.at) {
            phrases.push(self.phrase()?);
        }
        let mut distance = DEFAULT_DISTANCE;
        if self.is_at(Token::Comma) {
            self.at += 1;
            let digits = shown(self.tokens.get(self.at));
            self.take_text()?;
            distance = 0;
            for byte in digits.bytes() {
                if !byte.is_ascii_digit() {
                    return self.fail(format!("expected integer, got \"{digits}\""));
                }
                distance = distance
                    .saturating_mul(10)
                    .saturating_add((byte - b'0') as usize);
            }
        }
        self.take(Token::Close)?;
        // Другое слово перед скобкой SQLite замечает, дочитав её до конца.
        if !is_near {
            return self.fail(syntax_error(name.as_str()));
        }
        Some(self.keep(phrases, distance))
    }

    /// Запомнить непустые фразы; если таких нет, узел ни с чем не совпадает.
    fn keep(&mut self, phrases: Vec<Phrase>, distance: usize) -> Node {
        let mut numbers = Vec::new();
        for phrase in phrases {
            if !phrase.trigrams.is_empty() {
                numbers.push(self.phrases.len());
                self.phrases.push(phrase);
            }
        }
        if numbers.is_empty() {
            Node::Nothing
        } else {
            Node::Phrases(numbers, distance)
        }
    }

    fn phrase(&mut self) -> Option<Phrase> {
        let mut phrase = Phrase::default();
        loop {
            let (text, _) = self.take_text()?;
            add_trigrams(&mut phrase, text.as_str());
            // Тройка и так полная, поэтому `*` ничего не меняет.
            if self.is_at(Token::Star) {
                self.at += 1;
            }
            if !self.is_at(Token::Plus) {
                return Some(phrase);
            }
            self.at += 1;
        }
    }
}

fn leaf(node: Node) -> Tree {
    Tree { node, height: 0 }
}

fn push_part(parts: &mut Vec<Tree>, node: Node, colset: Option<bool>) {
    // Исключённая колонка гасит узел, но в перечне он остаётся и гасит весь перечень.
    match (colset, &node) {
        (Some(false), Node::Phrases(..)) => parts.push(leaf(Node::Or(Vec::new()))),
        _ => parts.push(leaf(node)),
    }
}

/// Соединить узлы через «и» или «или»; одинаковые соседние узлы сливаются.
fn join(left: Tree, right: Tree, both: bool) -> Option<Tree> {
    let mut children: Vec<Tree> = Vec::new();
    for tree in [left, right] {
        match (tree.node, both) {
            (Node::And(mut inner), true) | (Node::Or(mut inner), false) if !inner.is_empty() => {
                children.append(&mut inner);
            }
            (node, _) => children.push(Tree {
                node,
                height: tree.height,
            }),
        }
    }
    let mut height = 0;
    for child in &children {
        height = height.max(child.height + 1);
    }
    if height > MAX_HEIGHT {
        return None;
    }
    let node = if both {
        Node::And(children)
    } else {
        Node::Or(children)
    };
    Some(Tree { node, height })
}

/// Служебный запрос `*reads` или `*id`: строк он не даёт. Другие — ошибка.
fn special(query: &str) -> Result<Query, String> {
    let word = query
        .trim_start_matches(' ')
        .split(' ')
        .next()
        .unwrap_or("");
    if word.eq_ignore_ascii_case("reads") || word.eq_ignore_ascii_case("id") {
        return Ok(Query {
            phrases: Vec::new(),
            root: leaf(Node::Nothing),
        });
    }
    Err(format!("unknown special query: {word}"))
}

impl Query {
    /// `Err` — сообщение FTS5 о синтаксической ошибке.
    pub fn parse(query: &str) -> Result<Query, String> {
        if let Some(rest) = query.strip_prefix('*') {
            return special(rest);
        }
        let mut parser = Parser {
            tokens: tokenize(query),
            at: 0,
            phrases: Vec::new(),
            error: None,
        };
        match parser.any_of(0) {
            Some(root) if parser.at == parser.tokens.len() => Ok(Query {
                phrases: parser.phrases,
                root,
            }),
            _ => Err(parser.message()),
        }
    }
}

// ── Поиск ─────────────────────────────────────────────────────────────────

/// Слова процедуры в нижнем регистре; символов столько же, сколько в исходных.
fn folded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        out.push(fold(c));
    }
    out
}

/// Номера строк, где есть все тройки хотя бы одной фразы, по возрастанию.
fn candidates(query: &Query, tables: &Tables) -> Vec<usize> {
    let mut out = Vec::new();
    for phrase in &query.phrases {
        let mut rows: Option<Vec<usize>> = None;
        for needle in &phrase.needles {
            let mut found = tables.with_trigram(needle.as_str());
            if let Some(rows) = &rows {
                found = common(rows, &found);
            }
            if found.is_empty() {
                rows = None;
                break;
            }
            rows = Some(found);
        }
        out.append(&mut rows.unwrap_or_default());
    }
    out.sort();
    out.dedup();
    out
}

/// Общие номера двух возрастающих списков.
fn common(a: &[usize], b: &[usize]) -> Vec<usize> {
    let mut out = Vec::new();
    let mut at = 0;
    for row in a {
        while at < b.len() && b[at] < *row {
            at += 1;
        }
        if at < b.len() && b[at] == *row {
            out.push(*row);
        }
    }
    out
}

/// Места, где фраза начинается в строке.
fn places(phrase: &Phrase, text: &[char]) -> Vec<usize> {
    let mut out = Vec::new();
    let mut start = 0;
    while start + phrase.trigrams.len() + 1 < text.len() {
        let mut same = true;
        let mut at = start;
        for trigram in &phrase.trigrams {
            if text[at] != trigram[0] || text[at + 1] != trigram[1] || text[at + 2] != trigram[2] {
                same = false;
                break;
            }
            at += 1;
        }
        if same {
            out.push(start);
        }
        if phrase.first {
            break;
        }
        start += 1;
    }
    out
}

/// Сколько вхождений каждой фразы входит в сочетания на расстоянии `distance`. Все
/// списки непустые. Ноль у первой фразы — такого сочетания нет.
fn near(lists: &[&[usize]], sizes: &[usize], distance: usize) -> Vec<usize> {
    let mut at = vec![0; lists.len()];
    let mut counts = vec![0; lists.len()];
    let mut last: Vec<Option<usize>> = vec![None; lists.len()];
    let mut highest = lists[0][0];
    loop {
        // Сдвигать отставших, пока все не окажутся рядом с самым правым.
        let mut matched = false;
        while !matched {
            matched = true;
            let mut i = 0;
            while i < lists.len() {
                let lowest = highest.saturating_sub(sizes[i].saturating_add(distance));
                if lists[i][at[i]] < lowest || lists[i][at[i]] > highest {
                    matched = false;
                    while lists[i][at[i]] < lowest {
                        at[i] += 1;
                        if at[i] == lists[i].len() {
                            return counts;
                        }
                    }
                    highest = highest.max(lists[i][at[i]]);
                }
                i += 1;
            }
        }
        // Засчитать место и сдвинуть того, чьё следующее место левее.
        let mut step: Option<(usize, usize)> = None;
        let mut i = 0;
        while i < lists.len() {
            let place = lists[i][at[i]];
            if last[i] != Some(place) {
                counts[i] += 1;
                last[i] = Some(place);
            }
            if let Some(&next) = lists[i].get(at[i] + 1) {
                let better = match step {
                    Some((_, best)) => next < best,
                    None => true,
                };
                if better {
                    step = Some((i, next));
                }
            }
            i += 1;
        }
        match step {
            Some((i, _)) => {
                at[i] += 1;
                highest = lists[0][at[0]];
            }
            None => return counts,
        }
    }
}

/// Вхождения каждой фразы запроса; `None` — в строке есть не все её тройки.
type Found = Vec<Option<Vec<usize>>>;

fn find_phrases(query: &Query, text: &str) -> Found {
    let mut chars: Vec<char> = Vec::new();
    let mut out = Vec::with_capacity(query.phrases.len());
    for phrase in &query.phrases {
        let mut is_candidate = !phrase.needles.is_empty();
        for needle in &phrase.needles {
            if !text.contains(needle.as_str()) {
                is_candidate = false;
                break;
            }
        }
        if !is_candidate {
            out.push(None);
            continue;
        }
        if chars.is_empty() {
            chars.extend(text.chars());
        }
        out.push(Some(places(phrase, &chars)));
    }
    out
}

/// Строка, в которой есть все тройки фраз узла.
#[derive(Debug, Clone)]
struct Candidate {
    row: usize,
    is_match: bool,
    /// Вхождения первых фраз узла; следующие за неподошедшей не проверяются.
    counts: Vec<usize>,
}

fn candidate(
    query: &Query,
    numbers: &[usize],
    distance: usize,
    row: usize,
    found: &Found,
) -> Option<Candidate> {
    let mut lists = Vec::new();
    for number in numbers {
        match &found[*number] {
            Some(list) => lists.push(list.as_slice()),
            None => return None,
        }
    }
    let mut sizes = Vec::new();
    let mut counts = Vec::new();
    let mut at = 0;
    for list in &lists {
        counts.push(list.len());
        if list.is_empty() {
            return Some(Candidate {
                row,
                is_match: false,
                counts,
            });
        }
        sizes.push(query.phrases[numbers[at]].trigrams.len());
        at += 1;
    }
    if lists.len() > 1 {
        counts = near(&lists, &sizes, distance);
    }
    Some(Candidate {
        row,
        is_match: counts[0] > 0,
        counts,
    })
}

#[derive(Debug, Clone)]
enum Step {
    Nothing,
    Phrases {
        numbers: Vec<usize>,
        distance: usize,
        rows: Vec<Candidate>,
        at: usize,
    },
    And,
    Or,
    Not,
}

/// Узел запроса, стоящий на строке `row`.
#[derive(Debug, Clone)]
struct Cursor {
    step: Step,
    children: Vec<usize>,
    row: usize,
    is_end: bool,
    /// Строка содержит тройки, но не сами фразы.
    is_miss: bool,
}

/// Обход строк в том же порядке, что в SQLite.
///
/// Порядок важен для оценки: туда попадают вхождения всех фраз, чьи узлы стоят на
/// текущей строке, — в том числе фраз справа от `NOT` и ветвей `OR`, которые сами не
/// совпали.
struct Walk {
    cursors: Vec<Cursor>,
    root: usize,
    /// Вхождения фразы в строке, на которой стоит её узел, и сам узел.
    counts: Vec<usize>,
    owners: Vec<usize>,
}

impl Walk {
    fn new(query: &Query) -> Walk {
        let phrases = query.phrases.len();
        let mut out = Walk {
            cursors: Vec::new(),
            root: 0,
            counts: vec![0; phrases],
            owners: vec![0; phrases],
        };
        out.root = out.add(&query.root);
        out
    }

    /// Высота дерева не больше `MAX_HEIGHT`: это проверил разбор.
    fn add(&mut self, tree: &Tree) -> usize {
        let mut children = Vec::new();
        let step = match &tree.node {
            Node::Nothing => Step::Nothing,
            Node::Phrases(numbers, distance) => Step::Phrases {
                numbers: numbers.clone(),
                distance: *distance,
                rows: Vec::new(),
                at: 0,
            },
            Node::And(inner) | Node::Or(inner) => {
                for child in inner {
                    children.push(self.add(child));
                }
                match (&tree.node, children.is_empty()) {
                    (_, true) => Step::Nothing,
                    (Node::And(_), _) => Step::And,
                    _ => Step::Or,
                }
            }
            Node::Not(left, right) => {
                children.push(self.add(left));
                children.push(self.add(right));
                Step::Not
            }
        };
        let place = self.cursors.len();
        if let Step::Phrases { numbers, .. } = &step {
            for number in numbers {
                self.owners[*number] = place;
            }
        }
        self.cursors.push(Cursor {
            step,
            children,
            row: 0,
            is_end: false,
            is_miss: false,
        });
        place
    }

    fn add_row(&mut self, query: &Query, row: usize, found: &Found) {
        for cursor in &mut self.cursors {
            if let Step::Phrases {
                numbers,
                distance,
                rows,
                ..
            } = &mut cursor.step
            {
                if let Some(row) = candidate(query, numbers, *distance, row, found) {
                    rows.push(row);
                }
            }
        }
    }

    /// Встать на строку-кандидата с номером `at` в списке узла.
    fn land(&mut self, node: usize) {
        let cursor = &mut self.cursors[node];
        if let Step::Phrases {
            numbers, rows, at, ..
        } = &cursor.step
        {
            match rows.get(*at) {
                Some(found) => {
                    cursor.row = found.row;
                    cursor.is_miss = !found.is_match;
                    let mut i = 0;
                    while i < found.counts.len() {
                        self.counts[numbers[i]] = found.counts[i];
                        i += 1;
                    }
                }
                None => {
                    cursor.is_end = true;
                    cursor.is_miss = false;
                }
            }
        }
    }

    fn first(&mut self, node: usize) {
        let mut ended = 0;
        let mut i = 0;
        while i < self.cursors[node].children.len() {
            let child = self.cursors[node].children[i];
            self.first(child);
            if self.cursors[child].is_end {
                ended += 1;
            }
            i += 1;
        }
        let (starts_ended, row) = match self.cursors[node].children.first() {
            Some(first) => (self.cursors[*first].is_end, self.cursors[*first].row),
            None => (false, 0),
        };
        self.cursors[node].row = row;
        match self.cursors[node].step {
            Step::Nothing => self.cursors[node].is_end = true,
            Step::Phrases { .. } => self.land(node),
            Step::And if ended > 0 => self.end(node),
            Step::And => self.settle_and(node),
            Step::Or if ended == i => self.end(node),
            Step::Or => self.settle_or(node),
            Step::Not if starts_ended => self.cursors[node].is_end = true,
            Step::Not => self.settle_not(node),
        }
    }

    /// Следующая строка узла, а с `from` — не раньше неё.
    fn next(&mut self, node: usize, from: Option<usize>) {
        match &mut self.cursors[node].step {
            Step::Nothing => self.cursors[node].is_end = true,
            Step::Phrases { rows, at, .. } => {
                *at += 1;
                if let Some(from) = from {
                    while *at < rows.len() && rows[*at].row < from {
                        *at += 1;
                    }
                }
                self.land(node);
            }
            Step::Or => {
                let last = self.cursors[node].row;
                let mut i = 0;
                while i < self.cursors[node].children.len() {
                    let child = self.cursors[node].children[i];
                    let row = self.cursors[child].row;
                    let is_behind = match from {
                        Some(from) => row < from,
                        None => false,
                    };
                    if !self.cursors[child].is_end && (row == last || is_behind) {
                        self.next(child, from);
                    }
                    i += 1;
                }
                self.settle_or(node);
            }
            Step::And => {
                self.next(self.cursors[node].children[0], from);
                self.settle_and(node);
            }
            Step::Not => {
                self.next(self.cursors[node].children[0], from);
                self.settle_not(node);
            }
        }
    }

    fn settle_or(&mut self, node: usize) {
        let mut best = self.cursors[node].children[0];
        for child in &self.cursors[node].children {
            let (a, b) = (&self.cursors[best], &self.cursors[*child]);
            let is_earlier = !b.is_end && (a.is_end || b.row < a.row);
            let is_equal = !b.is_end && !a.is_end && b.row == a.row;
            if is_earlier || (is_equal && !b.is_miss) {
                best = *child;
            }
        }
        let (row, is_end, is_miss) = (
            self.cursors[best].row,
            self.cursors[best].is_end,
            self.cursors[best].is_miss,
        );
        let cursor = &mut self.cursors[node];
        cursor.row = row;
        cursor.is_end = is_end;
        cursor.is_miss = is_miss;
    }

    /// Свести все ветви «и» на одну строку.
    fn settle_and(&mut self, node: usize) {
        let mut last = self.cursors[node].row;
        let mut is_miss = false;
        let mut together = false;
        while !together {
            together = true;
            is_miss = false;
            let mut i = 0;
            while i < self.cursors[node].children.len() {
                let child = self.cursors[node].children[i];
                if self.cursors[child].is_end {
                    return self.end(node);
                }
                if last > self.cursors[child].row {
                    self.next(child, Some(last));
                    if self.cursors[child].is_end {
                        return self.end(node);
                    }
                }
                if last != self.cursors[child].row {
                    together = false;
                    last = self.cursors[child].row;
                }
                is_miss = is_miss || self.cursors[child].is_miss;
                i += 1;
            }
        }
        if is_miss && node != self.root {
            self.forget(node);
        }
        self.cursors[node].row = last;
        self.cursors[node].is_miss = is_miss;
    }

    /// Пропустить строки левой ветви, которые есть и в правой.
    fn settle_not(&mut self, node: usize) {
        let left = self.cursors[node].children[0];
        let right = self.cursors[node].children[1];
        while !self.cursors[left].is_end {
            let row = self.cursors[left].row;
            if !self.cursors[right].is_end && row > self.cursors[right].row {
                self.next(right, Some(row));
            }
            let other = &self.cursors[right];
            if other.is_end || other.row != row || other.is_miss {
                break;
            }
            self.next(left, None);
        }
        let (row, is_end, is_miss) = (
            self.cursors[left].row,
            self.cursors[left].is_end,
            self.cursors[left].is_miss,
        );
        let cursor = &mut self.cursors[node];
        cursor.row = row;
        cursor.is_end = is_end;
        cursor.is_miss = is_miss;
        if is_end {
            self.forget(right);
        }
    }

    fn end(&mut self, node: usize) {
        self.cursors[node].is_end = true;
        self.cursors[node].is_miss = false;
        let mut i = 0;
        while i < self.cursors[node].children.len() {
            self.end(self.cursors[node].children[i]);
            i += 1;
        }
    }

    /// Обнулить вхождения фраз узла.
    fn forget(&mut self, node: usize) {
        if let Step::Phrases { numbers, .. } = &self.cursors[node].step {
            for number in numbers {
                self.counts[*number] = 0;
            }
        }
        let mut i = 0;
        while i < self.cursors[node].children.len() {
            self.forget(self.cursors[node].children[i]);
            i += 1;
        }
    }

    /// Подходящие строки и вхождения фраз в каждой.
    fn collect(&mut self) -> Vec<(usize, Vec<usize>)> {
        let mut out = Vec::new();
        self.first(self.root);
        while !self.cursors[self.root].is_end {
            let row = self.cursors[self.root].row;
            if !self.cursors[self.root].is_miss {
                let mut counts = Vec::with_capacity(self.counts.len());
                let mut i = 0;
                while i < self.counts.len() {
                    let owner = &self.cursors[self.owners[i]];
                    let is_here = !owner.is_end && owner.row == row;
                    counts.push(if is_here { self.counts[i] } else { 0 });
                    i += 1;
                }
                out.push((row, counts));
            }
            self.next(self.root, None);
        }
        out
    }
}

const K1: f64 = 1.2;
const B: f64 = 0.75;

/// Номера подходящих строк и их оценка BM25 (меньше — лучше), лучшие сверху; при
/// равной оценке — по порядку строк.
pub fn search(query: &Query, tables: &Tables) -> Vec<(usize, f64)> {
    let mut hits = vec![0usize; query.phrases.len()];
    let mut walk = Walk::new(query);
    let mut reader = tables.terms_reader();
    let mut sizes: HashMap<usize, usize> = HashMap::new();
    for row in candidates(query, tables) {
        let text = folded(reader.terms(row).as_str());
        sizes.insert(row, text.chars().count().saturating_sub(2));
        let found = find_phrases(query, text.as_str());
        let mut i = 0;
        for list in &found {
            if let Some(list) = list {
                hits[i] += if list.is_empty() { 0 } else { 1 };
            }
            i += 1;
        }
        walk.add_row(query, row, &found);
    }
    let count = tables.terms_count() as f64;
    let average = tables.trigrams_count() as f64 / count;
    let mut weights = Vec::new();
    for hit in hits {
        let weight = ((count - hit as f64 + 0.5) / (hit as f64 + 0.5)).ln();
        weights.push(if weight <= 0.0 { 1e-6 } else { weight });
    }
    let mut out = Vec::new();
    for (row, counts) in walk.collect() {
        let size = sizes.get(&row).copied().unwrap_or_default() as f64;
        let mut score = 0.0;
        let mut i = 0;
        while i < counts.len() {
            let count = counts[i] as f64;
            let length = K1 * (1.0 - B + B * size / average);
            score += weights[i] * ((count * (K1 + 1.0)) / (count + length));
            i += 1;
        }
        out.push((row, -score));
    }
    out.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
    out
}
