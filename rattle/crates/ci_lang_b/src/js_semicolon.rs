//! Невидимая точка с запятой: где tree-sitter её ставит после объявления.
//!
//! Она ничего не занимает, но если перед ней стоял комментарий, он попадает
//! внутрь объявления: `type A = B // пояснение` кончается вместе с пояснением.
//! Правила перенесены из `scanner.c` грамматик JavaScript и TypeScript.

use crate::text::{byte_at, char_at};

/// Сколько комментариев подряд после объявления проверяем.
const MAX_COMMENTS: usize = 64;

struct Scanner<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Scanner<'_> {
    fn byte(&self) -> u8 {
        byte_at(self.bytes, self.at)
    }

    /// Длина пробельного символа в текущем месте; 0 — не пробел.
    fn space(&self) -> usize {
        match char_at(self.bytes, self.at) {
            Some((found, length)) if found.is_whitespace() => length,
            _ => 0,
        }
    }

    fn skip_spaces(&mut self) {
        loop {
            let length = self.space();
            if length == 0 {
                return;
            }
            self.at += length;
        }
    }

    fn at_end(&self) -> bool {
        self.at >= self.bytes.len()
    }

    /// Комментарий с текущего `/`. `None` — это не комментарий, иначе ответ на
    /// вопрос, был ли внутри перевод строки.
    fn skip_comment(&mut self) -> Option<bool> {
        let mut newline = false;
        match byte_at(self.bytes, self.at + 1) {
            b'/' => {
                while !self.at_end() && self.byte() != b'\n' {
                    self.at += 1;
                }
                newline = true;
            }
            b'*' => {
                self.at += 2;
                while !self.at_end()
                    && !(self.byte() == b'*' && byte_at(self.bytes, self.at + 1) == b'/')
                {
                    newline = newline || self.byte() == b'\n';
                    self.at += 1;
                }
                self.at = (self.at + 2).min(self.bytes.len());
            }
            _ => return None,
        }
        Some(newline)
    }

    /// Пробелы и комментарии до следующего токена; ложь — дальше знак деления.
    fn skip_all(&mut self) -> bool {
        loop {
            self.skip_spaces();
            if self.byte() != b'/' {
                return true;
            }
            if self.skip_comment().is_none() {
                return false;
            }
        }
    }

    /// `scan_automatic_semicolon` из JavaScript. `operator` — здесь мог бы
    /// стоять двоичный оператор, то есть мы в выражении.
    fn javascript(&mut self, operator: bool) -> bool {
        loop {
            if self.at_end() {
                return true;
            }
            if self.byte() == b'/' {
                // Подряд идут только строчные комментарии, блочный — последний.
                let mut accepted = true;
                while self.byte() == b'/' {
                    let block = byte_at(self.bytes, self.at + 1) == b'*';
                    match self.skip_comment() {
                        None => return false,
                        Some(newline) if block && self.byte() != b'/' => {
                            accepted = newline;
                            break;
                        }
                        Some(_) => self.skip_spaces(),
                    }
                }
                if accepted && !operator && self.byte() != b',' && self.byte() != b'=' {
                    return true;
                }
            }
            match self.byte() {
                b'}' => return true,
                b'\n' => break,
                _ => {}
            }
            let length = self.space();
            if length == 0 {
                // Сюда же приходит конец файла после комментария: сначала станет
                // токеном сам комментарий, а точка с запятой встанет уже за ним.
                return false;
            }
            self.at += length;
        }
        self.at += 1;
        if !self.skip_all() {
            return false;
        }
        match self.byte() {
            b'`' | b',' | b':' | b';' | b'*' | b'%' | b'>' | b'<' | b'=' | b'[' | b'(' | b'?'
            | b'^' | b'|' | b'&' | b'/' => false,
            b'.' => byte_at(self.bytes, self.at + 1).is_ascii_digit(),
            _ => self.starts_statement(),
        }
    }

    /// То же для TypeScript: комментарий в той же строке здесь не пропускается.
    fn typescript(&mut self, operator: bool) -> bool {
        loop {
            if self.at_end() {
                return true;
            }
            if self.byte() == b'}' {
                self.at += 1;
                self.skip_spaces();
                return self.byte() != b':' || operator;
            }
            let length = self.space();
            if length == 0 {
                return false;
            }
            let newline = self.byte() == b'\n';
            self.at += length;
            if newline {
                break;
            }
        }
        if !self.skip_all() {
            return false;
        }
        match self.byte() {
            b'`' | b',' | b':' | b';' | b'*' | b'%' | b'>' | b'<' | b'=' | b'?' | b'^' | b'|'
            | b'&' | b'/' | b'.' => false,
            b'(' | b'[' => !operator,
            _ => self.starts_statement(),
        }
    }

    /// Общий конец обоих правил: `++`, `--`, `!`, `in`, `instanceof`.
    fn starts_statement(&self) -> bool {
        let next = byte_at(self.bytes, self.at + 1);
        match self.byte() {
            b'+' => next == b'+',
            b'-' => next == b'-',
            b'!' => next != b'=',
            b'i' if next == b'n' => {
                let rest = match self.bytes.get(self.at + 2..) {
                    Some(rest) => rest,
                    None => return false,
                };
                if !byte_at(rest, 0).is_ascii_alphabetic() {
                    return false;
                }
                !rest.starts_with(b"stanceof") || byte_at(rest, 8).is_ascii_alphabetic()
            }
            _ => true,
        }
    }
}

/// Где кончается объявление, последний токен которого кончился в `end`: там же
/// или после комментария, за которым встала невидимая точка с запятой.
pub fn semicolon_end(source: &str, end: usize, typescript: bool, operator: bool) -> usize {
    let bytes = source.as_bytes();
    let mut place = end;
    for _ in 0..MAX_COMMENTS {
        let mut scanner = Scanner { bytes, at: place };
        let found = if typescript {
            scanner.typescript(operator)
        } else {
            scanner.javascript(operator)
        };
        if found {
            return place;
        }
        let mut scanner = Scanner { bytes, at: place };
        scanner.skip_spaces();
        let start = scanner.at;
        if scanner.byte() != b'/' || scanner.skip_comment().is_none() {
            return end;
        }
        place = scanner.at;
        if byte_at(bytes, start + 1) == b'/' {
            // Сам комментарий, в отличие от поиска точки с запятой, кончается и на `\r`.
            place = start;
            while place < scanner.at && bytes[place] != b'\r' {
                place += 1;
            }
        }
    }
    end
}
