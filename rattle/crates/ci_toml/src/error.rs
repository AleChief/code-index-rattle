//! Ошибки разбора и их запись, посимвольно как у крейта `toml`.

/// Отказ разбора: место в байтах и всё, из чего складывается текст ошибки.
pub(crate) struct Fail {
    pub at: usize,
    /// Окончательный отказ: другие варианты грамматики уже не пробуются.
    pub is_final: bool,
    /// Первая по вложенности метка: что именно разбирали.
    label: &'static str,
    expected: Vec<&'static str>,
    cause: String,
}

impl Fail {
    pub fn new(at: usize) -> Fail {
        Fail {
            at,
            is_final: false,
            label: "",
            expected: Vec::new(),
            cause: String::new(),
        }
    }
    pub fn because(at: usize, cause: String) -> Fail {
        let mut fail = Fail::new(at);
        fail.cause = cause;
        fail
    }
    pub fn labeled(mut self, label: &'static str) -> Fail {
        if self.label.is_empty() {
            self.label = label;
        }
        self
    }
    pub fn expecting(mut self, what: &'static str) -> Fail {
        self.expected.push(what);
        self
    }
    pub fn last(mut self) -> Fail {
        self.is_final = true;
        self
    }

    pub fn message(&self) -> String {
        let mut text = String::new();
        if !self.label.is_empty() {
            text.push_str("invalid ");
            text.push_str(self.label);
        }
        let mut i = 0;
        while i < self.expected.len() {
            if i > 0 {
                text.push_str(", ");
            } else {
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str("expected ");
            }
            text.push_str(self.expected[i]);
            i += 1;
        }
        if !self.cause.is_empty() {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(self.cause.as_str());
        }
        text
    }

    /// Полный текст ошибки: строка, столбец, сама строка и указатель на знак.
    pub fn describe(&self, text: &str) -> String {
        let bytes = text.as_bytes();
        let mut start = self.at.min(bytes.len());
        while start > 0 && start < bytes.len() && is_inside_char(bytes[start]) {
            start -= 1;
        }
        let mut end = start;
        if end < bytes.len() {
            end += 1;
        }
        while end < bytes.len() && is_inside_char(bytes[end]) {
            end += 1;
        }
        error_at(text, start, end, self.message().as_str())
    }
}

fn is_inside_char(byte: u8) -> bool {
    byte & 0xC0 == 0x80
}

/// Ошибка с указанием места `start..end`, как её пишет крейт `toml`. Подходит и для
/// ошибок проверки значений: места хранят `Item`, `Field` и `Table`.
pub fn error_at(text: &str, start: usize, end: usize, message: &str) -> String {
    let bytes = text.as_bytes();
    let (line, column) = position(bytes, start);
    let number = (line + 1).to_string();
    let content = line_text(text, line);
    let mut marks = end.saturating_sub(start);
    marks = marks.min(content.len().saturating_sub(column));

    let mut out = format!(
        "TOML parse error at line {}, column {}\n",
        line + 1,
        column + 1
    );
    push_times(&mut out, ' ', number.len() + 1);
    out.push_str("|\n");
    out.push_str(number.as_str());
    out.push_str(" | ");
    out.push_str(content);
    out.push('\n');
    push_times(&mut out, ' ', number.len() + 1);
    out.push('|');
    push_times(&mut out, ' ', column + 1);
    push_times(&mut out, '^', marks.max(1));
    out.push('\n');
    out.push_str(message);
    out.push('\n');
    out
}

fn push_times(out: &mut String, mark: char, times: usize) {
    let mut i = 0;
    while i < times {
        out.push(mark);
        i += 1;
    }
}

/// Строка и столбец от нуля. Столбец считается в знаках, но перед знаком не из
/// ASCII — в байтах: так делает `toml`, а сообщения сверяются с ним.
fn position(bytes: &[u8], at: usize) -> (usize, usize) {
    if bytes.is_empty() {
        return (0, at);
    }
    let last = bytes.len() - 1;
    let index = at.min(last);
    let beyond = at - index;
    let mut line = 0;
    let mut line_start = 0;
    let mut i = 0;
    while i < index {
        if bytes[i] == b'\n' {
            line += 1;
            line_start = i + 1;
        }
        i += 1;
    }
    let ends_char = index == last || !is_inside_char(bytes[index + 1]);
    let mut column = index - line_start;
    if ends_char {
        column = 0;
        i = line_start + 1;
        while i <= index {
            if !is_inside_char(bytes[i]) {
                column += 1;
            }
            i += 1;
        }
    }
    (line, column + beyond)
}

/// Строка текста по номеру от нуля, без `\n`.
fn line_text(text: &str, line: usize) -> &str {
    let bytes = text.as_bytes();
    let mut start = 0;
    let mut left = line;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            if left == 0 {
                return &text[start..i];
            }
            left -= 1;
            start = i + 1;
        }
        i += 1;
    }
    &text[start..]
}
