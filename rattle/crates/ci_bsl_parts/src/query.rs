//! Объекты метаданных в тексте запроса (`extract_query_usages`).
//!
//! Путь `Документ.Дата`, где `Документ` объявлен псевдонимом таблицы, — поле, а
//! не объект, если стоит не там, где называют источник или тип. Псевдоним виден
//! в своей области (запрос пакета, часть `ОБЪЕДИНИТЬ`, подзапрос) и вложенных.

use std::collections::{BTreeSet, HashSet};

/// Виды, адресуемые в запросе: русское и английское имя строчными, вид.
const KINDS: [(&str, &str, &str); 19] = [
    ("справочник", "catalog", "Catalog"),
    ("документ", "document", "Document"),
    ("перечисление", "enum", "Enum"),
    (
        "регистрсведений",
        "informationregister",
        "InformationRegister",
    ),
    (
        "регистрнакопления",
        "accumulationregister",
        "AccumulationRegister",
    ),
    (
        "регистрбухгалтерии",
        "accountingregister",
        "AccountingRegister",
    ),
    (
        "регистррасчета",
        "calculationregister",
        "CalculationRegister",
    ),
    (
        "планвидовхарактеристик",
        "chartofcharacteristictypes",
        "ChartOfCharacteristicTypes",
    ),
    ("плансчетов", "chartofaccounts", "ChartOfAccounts"),
    (
        "планвидоврасчета",
        "chartofcalculationtypes",
        "ChartOfCalculationTypes",
    ),
    ("планобмена", "exchangeplan", "ExchangePlan"),
    ("бизнеспроцесс", "businessprocess", "BusinessProcess"),
    ("задача", "task", "Task"),
    ("отчет", "report", "Report"),
    ("обработка", "dataprocessor", "DataProcessor"),
    ("константа", "constant", "Constant"),
    ("журналдокументов", "documentjournal", "DocumentJournal"),
    ("последовательность", "sequence", "Sequence"),
    ("критерийотбора", "filtercriterion", "FilterCriterion"),
];

fn is_word(symbol: char) -> bool {
    symbol.is_alphanumeric() || symbol == '_'
}

fn object_of(kind: &str, name: &str) -> Option<String> {
    let low = kind.to_lowercase();
    for (russian, english, canonical) in KINDS {
        if low.as_str() == russian || low.as_str() == english {
            return Some(format!("{canonical}.{name}"));
        }
    }
    None
}

/// Слово или одиночный символ и его место.
struct Token {
    /// Пусто у символа.
    word: String,
    low: String,
    symbol: char,
    start: usize,
    end: usize,
}

fn text_between(chars: &[char], from: usize, to: usize) -> String {
    let mut text = String::new();
    for symbol in &chars[from..to] {
        text.push(*symbol);
    }
    text
}

/// Лексемы запроса и отдельно тексты комментариев и строковых литералов, по
/// одной строке файла.
fn tokenize(text: &str) -> (Vec<Token>, Vec<Vec<char>>) {
    let chars: Vec<char> = text.chars().collect();
    let count = chars.len();
    let mut tokens: Vec<Token> = Vec::new();
    let mut pieces: Vec<Vec<char>> = Vec::new();
    let mut at = 0usize;
    while at < count {
        let symbol = chars[at];
        let start = at;
        if symbol == '/' && at + 1 < count && chars[at + 1] == '/' {
            while at < count && chars[at] != '\n' {
                at += 1;
            }
            pieces.push(chars[start..at].to_vec());
        } else if symbol == '"' {
            at = skip_literal(&chars, start + 1, &mut pieces);
        } else if is_word(symbol) {
            while at < count && is_word(chars[at]) {
                at += 1;
            }
            let word = text_between(&chars, start, at);
            let low = word.to_lowercase();
            tokens.push(Token {
                word,
                low,
                symbol: ' ',
                start,
                end: at,
            });
        } else {
            at += 1;
            if !symbol.is_whitespace() {
                let (word, low) = (String::new(), String::new());
                tokens.push(Token {
                    word,
                    low,
                    symbol,
                    start,
                    end: at,
                });
            }
        }
    }
    (tokens, pieces)
}

/// Литерал с места после кавычки; кавычка внутри удвоена. Возвращает место за ним.
fn skip_literal(chars: &[char], from: usize, pieces: &mut Vec<Vec<char>>) -> usize {
    let mut start = from;
    let mut at = from;
    while at < chars.len() {
        if chars[at] == '"' {
            if at + 1 < chars.len() && chars[at + 1] == '"' {
                at += 2;
                continue;
            }
            pieces.push(chars[start..at].to_vec());
            return at + 1;
        }
        if chars[at] == '\n' {
            pieces.push(chars[start..at].to_vec());
            start = at + 1;
        }
        at += 1;
    }
    pieces.push(chars[start.min(chars.len())..].to_vec());
    chars.len()
}

/// Объекты в комментарии или литерале: пути `слово.слово` без учёта псевдонимов.
fn plain_objects(chars: &[char], found: &mut BTreeSet<String>) {
    let count = chars.len();
    let mut at = 0usize;
    while at < count {
        if !is_word(chars[at]) {
            at += 1;
            continue;
        }
        // Путь берёт до трёх слов подряд, следующий начинается после них.
        let mut words: Vec<String> = Vec::new();
        loop {
            let start = at;
            while at < count && is_word(chars[at]) {
                at += 1;
            }
            words.push(text_between(chars, start, at));
            let more = at + 1 < count && chars[at] == '.' && is_word(chars[at + 1]);
            if words.len() == 3 || !more {
                break;
            }
            at += 1;
        }
        if words.len() > 1 {
            found.extend(object_of(words[0].as_str(), words[1].as_str()));
        }
    }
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
    all: Vec<Scope>,
    stack: Vec<usize>,
    /// Для каждой открытой скобки: подзапрос ли это.
    parens: Vec<bool>,
}

fn is_source_word(low: &str) -> bool {
    match low {
        "из"
        | "from"
        | "соединение"
        | "join"
        | "ссылка"
        | "refs"
        | "как"
        | "as"
        | "изменения"
        | "update" => true,
        _ => false,
    }
}

fn ends_table_list(low: &str) -> bool {
    match low {
        "выбрать"
        | "select"
        | "где"
        | "where"
        | "сгруппировать"
        | "group"
        | "имеющие"
        | "having"
        | "упорядочить"
        | "order"
        | "индексировать"
        | "index"
        | "итоги"
        | "totals"
        | "по"
        | "on"
        | "поместить"
        | "into" => true,
        _ => false,
    }
}

impl Scopes {
    fn add(&mut self, parent: Option<usize>) -> usize {
        self.all.push(Scope {
            parent,
            aliases: HashSet::new(),
            table_list: false,
            parens: 0,
        });
        self.all.len() - 1
    }

    fn current(&self) -> usize {
        self.stack.last().copied().unwrap_or(0)
    }

    fn word(&mut self, low: &str) {
        let at = self.current();
        if self.all[at].parens > 0 {
            return;
        }
        match low {
            "из" | "from" | "изменения" | "update" => self.all[at].table_list = true,
            "объединить" | "union" => {
                // Следующая часть объединения — своя область.
                let next = self.add(self.all[at].parent);
                self.stack.pop();
                self.stack.push(next);
            }
            _ => {
                if ends_table_list(low) {
                    self.all[at].table_list = false;
                }
            }
        }
    }

    fn symbol(&mut self, symbol: char, next: &str) {
        let at = self.current();
        match symbol {
            '(' => {
                let subquery = next == "выбрать" || next == "select";
                self.parens.push(subquery);
                if subquery {
                    let inner = self.add(Some(at));
                    self.stack.push(inner);
                } else {
                    self.all[at].parens += 1;
                }
            }
            ')' => match self.parens.pop() {
                Some(true) => {
                    if self.stack.len() > 1 {
                        self.stack.pop();
                    }
                }
                Some(false) => self.all[at].parens = self.all[at].parens.saturating_sub(1),
                None => {}
            },
            ';' => {
                // Новый запрос пакета.
                let next = self.add(None);
                self.stack.clear();
                self.stack.push(next);
                self.parens.clear();
            }
            _ => {}
        }
    }

    fn is_alias(&self, scope: usize, name: &str) -> bool {
        let mut current = Some(scope);
        while let Some(at) = current {
            if self.all[at].aliases.contains(name) {
                return true;
            }
            current = self.all[at].parent;
        }
        false
    }
}

fn is_symbol(tokens: &[Token], at: usize, symbol: char) -> bool {
    match tokens.get(at) {
        Some(token) => token.word.is_empty() && token.symbol == symbol,
        None => false,
    }
}

fn low_at(tokens: &[Token], at: usize) -> &str {
    match tokens.get(at) {
        Some(token) => token.low.as_str(),
        None => "",
    }
}

/// Называет ли слово после лексемы `prev` источник или тип.
fn is_source(tokens: &[Token], prev: usize, scope: &Scope) -> bool {
    if !tokens[prev].word.is_empty() {
        return is_source_word(low_at(tokens, prev));
    }
    match tokens[prev].symbol {
        ',' => scope.table_list && scope.parens == 0,
        '(' if prev > 0 => match low_at(tokens, prev - 1) {
            "тип" | "type" | "значение" | "value" => true,
            _ => false,
        },
        _ => false,
    }
}

/// Слово через точку вплотную к лексеме `at`.
fn next_word(tokens: &[Token], at: usize) -> Option<&Token> {
    let dot = tokens.get(at + 1)?;
    let word = tokens.get(at + 2)?;
    let joined = tokens.get(at)?.end == dot.start && dot.end == word.start;
    if is_symbol(tokens, at + 1, '.') && joined && !word.word.is_empty() {
        Some(word)
    } else {
        None
    }
}

/// Стоит ли символ вплотную перед лексемой `at`.
fn follows(tokens: &[Token], at: usize, symbol: char) -> bool {
    at > 0 && is_symbol(tokens, at - 1, symbol) && tokens[at - 1].end == tokens[at].start
}

fn code_objects(tokens: &[Token], found: &mut BTreeSet<String>) {
    let mut scopes = Scopes {
        all: Vec::new(),
        stack: vec![0],
        parens: Vec::new(),
    };
    scopes.add(None);
    // Для каждой лексемы: её область и стоит ли она в месте источника.
    let mut places: Vec<(usize, bool)> = Vec::new();
    // Фигурные скобки компоновки данных прозрачны.
    let mut prev: Option<usize> = None;
    let mut at = 0usize;
    for token in tokens {
        let scope = scopes.current();
        let mut source = false;
        if !token.word.is_empty() {
            if let Some(prev) = prev {
                source = is_source(tokens, prev, &scopes.all[scope]);
                let before = low_at(tokens, prev);
                // `КАК Документ.Заказ` и `КАК СТРОКА(10)` — приведение типа.
                let cast = is_symbol(tokens, at + 1, '.') || is_symbol(tokens, at + 1, '(');
                if (before == "как" || before == "as") && !cast {
                    scopes.all[scope].aliases.insert(token.low.clone());
                }
            }
            scopes.word(token.low.as_str());
        } else {
            scopes.symbol(token.symbol, low_at(tokens, at + 1));
        }
        places.push((scope, source));
        if !is_symbol(tokens, at, '{') && !is_symbol(tokens, at, '}') {
            prev = Some(at);
        }
        at += 1;
    }
    at = 0;
    while at < tokens.len() {
        let first = &tokens[at];
        let second = match next_word(tokens, at) {
            Some(second) if !first.word.is_empty() => second,
            _ => {
                at += 1;
                continue;
            }
        };
        let (scope, source) = places[at];
        let is_field = !source && scopes.is_alias(scope, first.low.as_str());
        if !follows(tokens, at, '.') && !follows(tokens, at, '&') && !is_field {
            found.extend(object_of(first.low.as_str(), second.word.as_str()));
        }
        at += if next_word(tokens, at + 2).is_some() {
            5
        } else {
            3
        };
    }
}

/// Объекты запроса без повторов, по возрастанию.
pub fn objects_in(text: &str) -> BTreeSet<String> {
    let (tokens, pieces) = tokenize(text);
    let mut found: BTreeSet<String> = BTreeSet::new();
    code_objects(&tokens, &mut found);
    for piece in pieces {
        plain_objects(&piece, &mut found);
    }
    found
}
