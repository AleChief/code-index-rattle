//! Лексемы тела процедуры: комментарии и пробелы отброшены, литералы — целиком.

use crate::names::{is_word, name_key, nfc, slice};
use crate::scan::{STRING_MARKER, scan_line, without_cr, word_end};

#[derive(Debug, Clone, PartialEq)]
pub enum Token {
    /// Ключ имени (`names::name_key`).
    Word(String),
    Str(String),
    Sym(char),
}

pub fn lex(body: &str) -> Vec<Token> {
    let mut out: Vec<Token> = Vec::new();
    let mut in_string = false;
    for raw in body.split('\n') {
        // Нормализация до разбора: в NFD знак над буквой разбил бы слово.
        let line = scan_line(nfc(without_cr(raw)).as_str(), in_string);
        in_string = line.in_string;
        let mut tokens = Vec::new();
        let mut ordinal = 0;
        let mut i = 0;
        while i < line.code.len() {
            let c = line.code[i];
            if is_word(c) {
                let end = word_end(&line.code, i);
                tokens.push(Token::Word(name_key(slice(&line.code, i, end).as_str())));
                i = end;
                continue;
            }
            i += 1;
            if c == STRING_MARKER {
                tokens.push(Token::Str(match line.strings.get(ordinal) {
                    Some(text) => text.clone(),
                    None => String::new(),
                }));
                ordinal += 1;
            } else if !c.is_whitespace() {
                tokens.push(Token::Sym(c));
            }
        }
        if !is_region(&tokens) {
            out.append(&mut tokens);
        }
    }
    out
}

/// Строка `#Область Имя` или `#КонецОбласти` без кода в хвосте.
fn is_region(line: &[Token]) -> bool {
    if !sym(line, 0, '#') {
        return false;
    }
    match word(line, 1) {
        "область" | "region" => {
            line.len() == 2 || (line.len() == 3 && !word(line, 2).is_empty())
        }
        "конецобласти" | "endregion" => line.len() == 2,
        _ => false,
    }
}

/// Слово на месте `at`; пусто, если там не слово.
pub fn word(tokens: &[Token], at: usize) -> &str {
    match tokens.get(at) {
        Some(Token::Word(word)) => word.as_str(),
        _ => "",
    }
}

pub fn sym(tokens: &[Token], at: usize, wanted: char) -> bool {
    match tokens.get(at) {
        Some(Token::Sym(symbol)) => *symbol == wanted,
        _ => false,
    }
}

/// Место на `count` лексем левее; за началом — место, где лексемы нет.
pub fn back(at: usize, count: usize) -> usize {
    if at >= count { at - count } else { usize::MAX }
}

pub fn is_new(word: &str) -> bool {
    word == "новый" || word == "new"
}

pub fn is_export(word: &str) -> bool {
    word == "экспорт" || word == "export"
}

/// `Выполнить` и `Вычислить` исполняют текст, который может изменить любую переменную.
pub fn is_execute(word: &str) -> bool {
    match word {
        "выполнить" | "execute" | "вычислить" | "eval" => true,
        _ => false,
    }
}

pub fn is_function(word: &str) -> bool {
    word == "функция" || word == "function"
}

/// `Процедура` или `Функция`.
pub fn is_routine(word: &str) -> bool {
    word == "процедура" || word == "procedure" || is_function(word)
}

pub fn is_end_function(word: &str) -> bool {
    word == "конецфункции" || word == "endfunction"
}

pub fn is_by_value(word: &str) -> bool {
    word == "знач" || word == "val"
}

pub fn is_return(word: &str) -> bool {
    word == "возврат" || word == "return"
}

pub fn is_undefined(word: &str) -> bool {
    word == "неопределено" || word == "undefined"
}

/// Начинается ли с лексемы `at` оператор: присваивание стоит только там, в прочих
/// местах `Имя = …` — сравнение.
pub fn statement_start(tokens: &[Token], at: usize) -> bool {
    if at == 0 {
        return true;
    }
    match tokens.get(at - 1) {
        // `)` перед именем — конец заголовка процедуры, `:` — метка.
        Some(Token::Sym(symbol)) => *symbol == ';' || *symbol == ')' || *symbol == ':',
        Some(Token::Word(word)) => match word.as_str() {
            "конецесли"
            | "endif"
            | "конеццикла"
            | "enddo"
            | "конецпопытки"
            | "endtry"
            | "тогда"
            | "then"
            | "иначе"
            | "else"
            | "цикл"
            | "do"
            | "попытка"
            | "try"
            | "исключение"
            | "except"
            | "экспорт"
            | "export" => true,
            _ => false,
        },
        _ => false,
    }
}

/// Слово, перед которым последний оператор блока может стоять без `;`.
pub fn is_block_end(word: &str) -> bool {
    match word {
        "конецесли"
        | "endif"
        | "иначе"
        | "else"
        | "иначеесли"
        | "elsif"
        | "конеццикла"
        | "enddo"
        | "исключение"
        | "except"
        | "конецпопытки"
        | "endtry"
        | "конецпроцедуры"
        | "endprocedure"
        | "конецфункции"
        | "endfunction"
        | "конецобласти"
        | "endregion" => true,
        _ => false,
    }
}

pub fn statement_end(tokens: &[Token], at: usize) -> bool {
    match tokens.get(at) {
        None => true,
        Some(Token::Sym(symbol)) => *symbol == ';',
        Some(Token::Word(word)) => is_block_end(word.as_str()),
        Some(Token::Str(_)) => false,
    }
}
