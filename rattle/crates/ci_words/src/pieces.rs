//! Части слов: какие токены могут их содержать.

use crate::fulltext::ODD;
use crate::unicode::{fold_token_char, is_token_char};

/// Короче искать незачем: такая часть есть в слишком многих словах.
const SHORTEST: usize = 3;

/// Часть токена: на каждом месте — один из символов в том виде, в каком их хранит индекс.
struct Part {
    places: Vec<Vec<char>>,
    /// Та же часть строкой, если на каждом месте символ один.
    text: Option<String>,
}

/// Несколько частей; токену достаточно любой.
pub struct Pieces {
    parts: Vec<Part>,
}

/// Символы места так, как их хранит индекс. `None` — среди них есть такой, на котором
/// токен кончается или который в нём пропускается.
fn folded(choices: &[char]) -> Option<Vec<char>> {
    let mut out = Vec::new();
    for c in choices {
        if !is_token_char(*c) {
            if c.is_alphanumeric() {
                // Документы с такими буквами отбираются все.
                continue;
            }
            return None;
        }
        let c = fold_token_char(*c)?;
        if !out.contains(&c) {
            out.push(c);
        }
    }
    if out.is_empty() { None } else { Some(out) }
}

/// Самый длинный участок, который целиком попадает в один токен.
fn longest(piece: &[Vec<char>]) -> Vec<Vec<char>> {
    let mut best: Vec<Vec<char>> = Vec::new();
    let mut current: Vec<Vec<char>> = Vec::new();
    for choices in piece {
        match folded(choices) {
            Some(place) => current.push(place),
            None => current.clear(),
        }
        if current.len() > best.len() {
            best = current.clone();
        }
    }
    best
}

fn text_of(places: &[Vec<char>]) -> Option<String> {
    let mut text = String::new();
    for place in places {
        if place.len() != 1 {
            return None;
        }
        text.push(place[0]);
    }
    Some(text)
}

impl Part {
    fn is_in(&self, word: &str) -> bool {
        if let Some(text) = &self.text {
            return word.contains(text.as_str());
        }
        let word: Vec<char> = word.chars().collect();
        let mut start = 0;
        while start + self.places.len() <= word.len() {
            let mut len = 0;
            while len < self.places.len() && self.places[len].contains(&word[start + len]) {
                len += 1;
            }
            if len == self.places.len() {
                return true;
            }
            start += 1;
        }
        false
    }
}

impl Pieces {
    /// `pieces` — по списку символов на каждое место. `None` — отбирать по ним нельзя.
    pub fn of(pieces: &[Vec<Vec<char>>]) -> Option<Pieces> {
        let mut parts = Vec::new();
        for piece in pieces {
            let places = longest(piece);
            if places.len() < SHORTEST {
                return None;
            }
            parts.push(Part {
                text: text_of(&places),
                places,
            });
        }
        if parts.is_empty() {
            None
        } else {
            Some(Pieces { parts })
        }
    }

    /// Есть ли в токене хотя бы одна из частей.
    pub fn fits(&self, word: &str) -> bool {
        if word == ODD {
            return true;
        }
        for part in &self.parts {
            if part.is_in(word) {
                return true;
            }
        }
        false
    }
}
