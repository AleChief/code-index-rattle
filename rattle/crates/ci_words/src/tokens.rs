//! Токенайзер unicode61, как в SQLite FTS5.

use crate::unicode::{fold_token_char, is_diacritic, is_token_char};

/// Символы до этого кода разбираются по таблице: латиница, греческий и кириллица.
const QUICK: usize = 0x500;
/// Не символ токена.
const OUTSIDE: u32 = u32::MAX;

/// Разбирает тексты на токены. Таблица заводится один раз на все тексты и ничего не решает:
/// без неё тот же ответ получается медленнее.
pub struct Tokenizer {
    quick: Vec<u32>,
}

/// Место в тексте, до которого дошёл разбор.
pub struct Tokens<'a> {
    text: &'a str,
    at: usize,
    /// Встретилась буква или цифра, которой нет среди символов токена: таблицы SQLite
    /// старше нынешнего Unicode.
    pub is_odd: bool,
}

impl Default for Tokenizer {
    fn default() -> Tokenizer {
        Tokenizer::new()
    }
}

impl Tokenizer {
    pub fn new() -> Tokenizer {
        let mut quick = Vec::with_capacity(QUICK);
        let mut code = 0;
        while code < QUICK as u32 {
            let folded = match char::from_u32(code) {
                Some(c) if is_token_char(c) => fold_token_char(c),
                _ => None,
            };
            quick.push(match folded {
                Some(folded) => folded as u32,
                None => OUTSIDE,
            });
            code += 1;
        }
        Tokenizer { quick }
    }

    pub fn start<'a>(&self, text: &'a str) -> Tokens<'a> {
        Tokens {
            text,
            at: 0,
            is_odd: false,
        }
    }

    /// Следующий токен в том виде, в каком его хранит индекс. `false` — текст кончился.
    pub fn next(&self, tokens: &mut Tokens, token: &mut String) -> bool {
        token.clear();
        let mut inside = false;
        let mut at = tokens.at;
        for c in tokens.text[tokens.at..].chars() {
            at += c.len_utf8();
            let code = c as usize;
            if code < self.quick.len() {
                let folded = self.quick[code];
                if folded != OUTSIDE {
                    inside = true;
                    if let Some(folded) = char::from_u32(folded) {
                        token.push(folded);
                    }
                    continue;
                }
            }
            if is_token_char(c) || (inside && is_diacritic(c)) {
                inside = true;
                if let Some(folded) = fold_token_char(c) {
                    token.push(folded);
                }
            } else {
                if code >= 128 && c.is_alphanumeric() {
                    tokens.is_odd = true;
                }
                if inside {
                    tokens.at = at;
                    return true;
                }
            }
        }
        tokens.at = tokens.text.len();
        inside
    }
}

/// Токены короткого текста списком.
pub fn tokenize(text: &str) -> Vec<String> {
    let tokenizer = Tokenizer { quick: Vec::new() };
    let mut out = Vec::new();
    let mut tokens = tokenizer.start(text);
    let mut token = String::new();
    while tokenizer.next(&mut tokens, &mut token) {
        out.push(token.clone());
    }
    out
}
