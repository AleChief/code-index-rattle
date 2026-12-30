//! Полнотекстовый поиск как в SQLite FTS5: токены unicode61, фразы с префиксом, `OR`, bm25.
//!
//! Здесь разбор запроса и счёт весов; где стоят слова, знает `Index::matches`.

use ci_base::index::{Found, Ref};
pub use ci_words::tokens::tokenize;

/// Фраза запроса: токены подряд, последний — префикс, если `prefix`.
#[derive(Debug, Clone, Default)]
pub struct Phrase {
    pub tokens: Vec<String>,
    pub prefix: bool,
}

/// Запрос: фразы через `OR`.
#[derive(Debug, Clone, Default)]
pub struct Query {
    pub phrases: Vec<Phrase>,
}

/// Слова запроса: буквы, цифры и `_`, хотя бы одна буква или цифра.
fn query_words(query: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut meaningful = false;
    for c in query.chars() {
        if c.is_alphanumeric() || c == '_' {
            meaningful = meaningful || c != '_';
            current.push(c);
            continue;
        }
        if meaningful {
            out.push(current);
        }
        current = String::new();
        meaningful = false;
    }
    if meaningful {
        out.push(current);
    }
    out
}

/// Место разбора запроса FTS5 из одних знаков.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spot {
    /// Ждём условие: начало запроса или скобки.
    Start,
    /// После слова, которое ещё может оказаться столбцом или `NEAR`.
    Word,
    /// После законченного условия.
    Next,
    /// После `^` — только слово.
    Caret,
    /// Внутри `{…}` — имена столбцов.
    Columns,
    /// После закрытой скобки.
    Closed,
    /// `слово(` ждёт фразы, `NearNext` — после первой из них.
    Near,
    NearNext,
    /// После запятой внутри `слово(…)`: расстояние и скобка.
    NearDistance,
    NearEnd,
}

/// Знаки, из которых FTS5 складывает слово. Букв и цифр здесь уже нет.
fn is_word_char(c: char) -> bool {
    c == '_' || c == '\u{1a}' || !c.is_ascii()
}

fn is_word(mark: &str) -> bool {
    match mark.chars().next() {
        Some(c) => is_word_char(c),
        None => false,
    }
}

/// Слова и знаки запроса. Знаки — по одному, `\0` кончает запрос.
fn syntax_marks(query: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    for c in query.chars() {
        if is_word_char(c) {
            word.push(c);
            continue;
        }
        if !word.is_empty() {
            out.push(word);
            word = String::new();
        }
        if c == '\0' {
            break;
        }
        if c != ' ' && c != '\t' && c != '\n' && c != '\r' {
            out.push(c.to_string());
        }
    }
    if !word.is_empty() {
        out.push(word);
    }
    out
}

/// Куда ведёт слово или знак. `None` — здесь он ошибочен.
fn syntax_step(spot: Spot, mark: &str, depth: &mut usize) -> Option<Spot> {
    let in_list = matches!(spot, Spot::Start | Spot::Word | Spot::Next);
    if is_word(mark) {
        return match spot {
            Spot::Start | Spot::Word | Spot::Next => Some(Spot::Word),
            Spot::Caret => Some(Spot::Next),
            Spot::Near | Spot::NearNext => Some(Spot::NearNext),
            Spot::NearDistance => Some(Spot::NearEnd),
            Spot::Columns | Spot::Closed | Spot::NearEnd => None,
        };
    }
    match mark {
        "^" if in_list => Some(Spot::Caret),
        "{" if in_list => Some(Spot::Columns),
        "(" if spot == Spot::Start => {
            *depth += 1;
            Some(Spot::Start)
        }
        "(" if spot == Spot::Word => Some(Spot::Near),
        "," if spot == Spot::NearNext => Some(Spot::NearDistance),
        ")" if spot == Spot::Closed || (in_list && spot != Spot::Start) => {
            if *depth == 0 {
                return None;
            }
            *depth -= 1;
            Some(Spot::Closed)
        }
        _ => None,
    }
}

/// Незнакомый FTS5 знак: о нём он сообщает раньше, чем о слове перед ним.
fn foreign_mark(next: Option<&String>) -> Option<String> {
    let next = next?.as_str();
    if is_word(next) || "(){}:^,".contains(next) {
        return None;
    }
    Some(format!("fts5: syntax error near \"{next}\""))
}

/// Ошибка разбора запроса из одних знаков: такой текст уходит в FTS5 как есть.
fn syntax_error(query: &str) -> Option<String> {
    // Знаки FTS5 экранируются кавычками целиком, такая фраза пуста и ошибки не даёт.
    if query.contains('-') || query.contains('+') || query.contains('*') || query.contains('"') {
        return None;
    }
    let mut spot = Spot::Start;
    let mut depth = 0;
    let mut word = String::new();
    let marks = syntax_marks(query);
    let mut at = 0;
    while at < marks.len() {
        let mark = marks[at].as_str();
        at += 1;
        if mark == ")" && matches!(spot, Spot::NearNext | Spot::NearEnd) {
            if let Some(message) = foreign_mark(marks.get(at)) {
                return Some(message);
            }
            // Скобка возможна только у `NEAR`, а здесь другое слово.
            return Some(format!("fts5: syntax error near \"{word}\""));
        }
        if spot == Spot::Word && mark == ":" {
            return Some(format!("no such column: {word}"));
        }
        if spot == Spot::Columns && is_word(mark) {
            if let Some(message) = foreign_mark(marks.get(at)) {
                return Some(message);
            }
            return Some(format!("no such column: {mark}"));
        }
        spot = match syntax_step(spot, mark, &mut depth) {
            Some(next) => next,
            None => return Some(format!("fts5: syntax error near \"{mark}\"")),
        };
        if spot == Spot::Word {
            word = mark.to_string();
        }
    }
    let ended = depth == 0 && matches!(spot, Spot::Word | Spot::Next | Spot::Closed);
    if ended {
        None
    } else {
        Some("fts5: syntax error near \"\"".to_string())
    }
}

/// Запрос нечёткого поиска: каждое слово — префикс, слова через `OR`.
pub fn or_query(query: &str) -> Result<Query, String> {
    let words = query_words(query);
    if words.is_empty() {
        return match syntax_error(query) {
            Some(message) => Err(message),
            None => Ok(Query::default()),
        };
    }
    let mut phrases = Vec::new();
    for word in words {
        phrases.push(Phrase {
            tokens: tokenize(word.as_str()),
            prefix: true,
        });
    }
    Ok(Query { phrases })
}

/// Фраза «имя целиком». `None` — в имени нет ни буквы, ни цифры.
pub fn name_phrase(name: &str) -> Option<Phrase> {
    let mut any = false;
    for c in name.chars() {
        if c.is_alphanumeric() {
            any = true;
            break;
        }
    }
    if !any {
        return None;
    }
    let mut joined = String::new();
    for c in name.chars() {
        joined.push(if c.is_alphanumeric() { c } else { ' ' });
    }
    Some(Phrase {
        tokens: tokenize(joined.as_str()),
        prefix: false,
    })
}

/// Сколько раз фраза встречается в столбце.
pub fn phrase_count(tokens: &[String], phrase: &Phrase) -> usize {
    let size = phrase.tokens.len();
    if size == 0 || tokens.len() < size {
        return 0;
    }
    let mut count = 0;
    let mut at = 0;
    while at + size <= tokens.len() {
        let mut same = true;
        let mut part = 0;
        while part < size {
            let have = tokens[at + part].as_str();
            let want = phrase.tokens[part].as_str();
            let fits = if phrase.prefix && part + 1 == size {
                have.starts_with(want)
            } else {
                have == want
            };
            if !fits {
                same = false;
                break;
            }
            part += 1;
        }
        if same {
            count += 1;
        }
        at += 1;
    }
    count
}

/// Есть ли в столбце хотя бы одна фраза запроса.
pub fn any_phrase(text: &str, query: &Query) -> bool {
    let tokens = tokenize(text);
    for phrase in &query.phrases {
        if phrase_count(&tokens, phrase) > 0 {
            return true;
        }
    }
    false
}

/// bm25 документов, где есть хоть одна фраза (меньше — лучше). Фразы добавляются по одной:
/// списки всех сразу у длинного запроса заняли бы гигабайты.
pub struct Ranking {
    weights: [f64; 4],
    /// Число всех документов и средняя их длина в токенах.
    rows: f64,
    average: f64,
    /// По возрастанию места.
    sums: Vec<(Ref, f64)>,
}

impl Ranking {
    /// `totals` — число всех документов и токенов в них.
    pub fn new(weights: [f64; 4], totals: (usize, u64)) -> Ranking {
        let rows = totals.0 as f64;
        Ranking {
            weights,
            rows,
            average: if totals.0 == 0 {
                1.0
            } else {
                totals.1 as f64 / rows
            },
            sums: Vec::new(),
        }
    }

    /// Вклад одной фразы в вес документа.
    fn weight(&self, rarity: f64, found: &Found) -> f64 {
        let k1 = 1.2;
        let b = 0.75;
        let mut freq = 0.0;
        let mut column = 0;
        while column < self.weights.len() && column < found.counts.len() {
            freq += self.weights[column] * found.counts[column] as f64;
            column += 1;
        }
        rarity
            * ((freq * (k1 + 1.0)) / (freq + k1 * (1.0 - b + b * found.size as f64 / self.average)))
    }

    /// Добавляет документы одной фразы. `list` — по возрастанию места.
    pub fn add(&mut self, list: &[Found]) {
        if list.is_empty() {
            return;
        }
        let hit = list.len() as f64;
        let idf = ((self.rows - hit + 0.5) / (hit + 0.5)).ln();
        let rarity = if idf <= 0.0 { 1e-6 } else { idf };
        let mut out = Vec::with_capacity(self.sums.len().max(list.len()));
        let mut at = 0;
        for found in list {
            while at < self.sums.len() && self.sums[at].0 < found.at {
                out.push(self.sums[at]);
                at += 1;
            }
            let mut sum = 0.0;
            if at < self.sums.len() && self.sums[at].0 == found.at {
                sum = self.sums[at].1;
                at += 1;
            }
            out.push((found.at, sum + self.weight(rarity, found)));
        }
        while at < self.sums.len() {
            out.push(self.sums[at]);
            at += 1;
        }
        self.sums = out;
    }

    /// Документы и их bm25 по возрастанию места.
    pub fn finish(self) -> Vec<(Ref, f64)> {
        let mut out = self.sums;
        for entry in out.iter_mut() {
            entry.1 = -entry.1;
        }
        out
    }
}
