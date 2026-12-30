//! Строки `#Если … #КонецЕсли` и `#Удаление` в тексте модуля.

use crate::names::{is_word, lower};

/// Символы, которыми строка препроцессора помечается в коде модуля.
pub const PP_OPEN: char = '\u{1}';
pub const PP_MID: char = '\u{2}';
pub const PP_CLOSE: char = '\u{3}';
pub const PP_DELETE: char = '\u{4}';
pub const PP_END_DELETE: char = '\u{5}';

/// Предел вложенности скобок и `НЕ` в условии. Более глубокое условие считается
/// неразобранным.
const MAX_CONDITION_DEPTH: usize = 100;

/// Метка строки препроцессора. `None` — строка не делит код на варианты
/// (`#Вставка`, `#Область`).
pub fn mark(line: &str) -> Option<char> {
    let text = line.trim_start().trim_start_matches('#').trim_start();
    let mut word = String::new();
    for c in text.chars() {
        if !is_word(c) {
            break;
        }
        word.push(c);
    }
    match lower(word.as_str()).as_str() {
        "если" | "if" => Some(PP_OPEN),
        "иначеесли" | "elsif" | "иначе" | "else" => Some(PP_MID),
        "конецесли" | "endif" => Some(PP_CLOSE),
        "удаление" | "delete" => Some(PP_DELETE),
        "конецудаления" | "enddelete" => Some(PP_END_DELETE),
        _ => None,
    }
}

/// Пробел, перевод строки или метка препроцессора.
pub fn is_gap(c: char) -> bool {
    c.is_whitespace() || (c >= PP_OPEN && c <= PP_END_DELETE)
}

/// Условие ветки. `#Иначе` — `True`.
#[derive(Debug, Clone, PartialEq)]
pub enum Condition {
    True,
    Symbol(String),
    Not(Box<Condition>),
    All(Vec<Condition>),
    Any(Vec<Condition>),
}

struct Tokens {
    words: Vec<String>,
    at: usize,
}

impl Tokens {
    fn peek(&self) -> &str {
        match self.words.get(self.at) {
            Some(word) => word.as_str(),
            None => "",
        }
    }
}

/// Условие строки `#Если`, `#ИначеЕсли` или `#Иначе`; `None` — не разобрано.
pub fn condition(line: &str) -> Option<Condition> {
    let mut words = split(line.trim_start().trim_start_matches('#'))?;
    if words.is_empty() {
        return None;
    }
    let keyword = words.remove(0);
    if keyword == "иначе" || keyword == "else" {
        return if words.is_empty() {
            Some(Condition::True)
        } else {
            None
        };
    }
    match words.pop() {
        Some(last) if last == "тогда" || last == "then" => {}
        _ => return None,
    }
    let mut tokens = Tokens { words, at: 0 };
    let parsed = any_of(&mut tokens, 0)?;
    if tokens.at == tokens.words.len() {
        Some(parsed)
    } else {
        None
    }
}

fn split(text: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word = String::new();
    for c in text.chars() {
        if is_word(c) {
            word.push(c);
            continue;
        }
        if !word.is_empty() {
            words.push(lower(word.as_str()));
            word.clear();
        }
        if c == '(' || c == ')' {
            words.push(c.to_string());
        } else if !c.is_whitespace() {
            return None;
        }
    }
    if !word.is_empty() {
        words.push(lower(word.as_str()));
    }
    Some(words)
}

fn any_of(tokens: &mut Tokens, depth: usize) -> Option<Condition> {
    let mut parts = vec![all_of(tokens, depth)?];
    while tokens.peek() == "или" || tokens.peek() == "or" {
        tokens.at += 1;
        parts.push(all_of(tokens, depth)?);
    }
    if parts.len() == 1 {
        parts.pop()
    } else {
        Some(Condition::Any(parts))
    }
}

fn all_of(tokens: &mut Tokens, depth: usize) -> Option<Condition> {
    let mut parts = vec![single(tokens, depth)?];
    while tokens.peek() == "и" || tokens.peek() == "and" {
        tokens.at += 1;
        parts.push(single(tokens, depth)?);
    }
    if parts.len() == 1 {
        parts.pop()
    } else {
        Some(Condition::All(parts))
    }
}

fn single(tokens: &mut Tokens, depth: usize) -> Option<Condition> {
    if depth >= MAX_CONDITION_DEPTH {
        return None;
    }
    let word = tokens.words.get(tokens.at)?.clone();
    tokens.at += 1;
    match word.as_str() {
        "не" | "not" => Some(Condition::Not(Box::new(single(tokens, depth + 1)?))),
        "(" => {
            let inner = any_of(tokens, depth + 1)?;
            if tokens.peek() != ")" {
                return None;
            }
            tokens.at += 1;
            Some(inner)
        }
        ")" | "и" | "and" | "или" | "or" => None,
        _ => Some(Condition::Symbol(english_symbol(word))),
    }
}

/// Символ препроцессора в английском написании: `#Если Сервер` и `#If Server` равны.
fn english_symbol(name: String) -> String {
    let english = match name.as_str() {
        "клиент" => "client",
        "сервер" => "server",
        "наклиенте" => "atclient",
        "насервере" => "atserver",
        "тонкийклиент" => "thinclient",
        "вебклиент" => "webclient",
        "внешнеесоединение" => "externalconnection",
        "толстыйклиентобычноеприложение" => {
            "thickclientordinaryapplication"
        }
        "толстыйклиентуправляемоеприложение" => {
            "thickclientmanagedapplication"
        }
        "мобильныйклиент" => "mobileclient",
        "мобильноеприложениеклиент" => "mobileappclient",
        "мобильноеприложениесервер" => "mobileappserver",
        "мобильныйавтономныйсервер" => "mobilestandaloneserver",
        _ => return name,
    };
    english.to_string()
}

/// Ветка для кода внутри `#Удаление`: его нет ни в одном варианте.
pub const DELETED: usize = usize::MAX;

struct Block {
    /// Номера условий веток.
    conditions: Vec<usize>,
    /// Ветка, в которой стоит блок; 0 — вне блоков.
    outer: usize,
}

/// Блоки `#Если` модуля. Ветки нумеруются с единицы, 0 — код вне блоков.
pub struct Branches {
    blocks: Vec<Block>,
    /// Блок и номер ветки в нём.
    branches: Vec<(usize, usize)>,
    /// Ветка каждого символа; пусто, если строк препроцессора нет.
    places: Vec<usize>,
}

impl Branches {
    pub fn new(code: &[char]) -> Branches {
        let mut this = Branches {
            blocks: Vec::new(),
            branches: Vec::new(),
            places: Vec::new(),
        };
        let mut found = false;
        for c in code {
            if *c == PP_OPEN || *c == PP_DELETE {
                found = true;
                break;
            }
        }
        if !found {
            return this;
        }
        let mut open: Vec<usize> = Vec::new();
        let mut current = 0;
        let mut deleted: usize = 0;
        let mut condition = 0;
        for c in code {
            match *c {
                PP_OPEN => {
                    let block = this.blocks.len();
                    this.blocks.push(Block {
                        conditions: vec![condition],
                        outer: current,
                    });
                    condition += 1;
                    open.push(block);
                    this.branches.push((block, 0));
                    current = this.branches.len();
                }
                PP_MID => {
                    if let Some(&block) = open.last() {
                        this.branches
                            .push((block, this.blocks[block].conditions.len()));
                        this.blocks[block].conditions.push(condition);
                        current = this.branches.len();
                    }
                    condition += 1;
                }
                PP_CLOSE => {
                    if let Some(block) = open.pop() {
                        current = this.blocks[block].outer;
                    }
                }
                PP_DELETE => deleted += 1,
                PP_END_DELETE => deleted = deleted.saturating_sub(1),
                _ => {}
            }
            this.places
                .push(if deleted > 0 { DELETED } else { current });
        }
        this
    }

    pub fn place(&self, position: usize) -> usize {
        match self.places.get(position) {
            Some(&branch) => branch,
            None => 0,
        }
    }

    pub fn parent(&self, branch: usize) -> usize {
        self.blocks[self.branches[branch - 1].0].outer
    }

    /// Условия веток до этой включительно: действует первая истинная.
    pub fn candidates(&self, branch: usize) -> &[usize] {
        let (block, index) = self.branches[branch - 1];
        &self.blocks[block].conditions[..index + 1]
    }
}
