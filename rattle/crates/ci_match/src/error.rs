//! Ошибка разбора выражения и её текст — построчно такой же, как у крейта `regex`.

/// Участок шаблона в символах: `[start, end)`.
pub type Span = (usize, usize);

#[derive(Debug, Clone)]
pub struct SyntaxError {
    pub message: String,
    pub span: Span,
    /// Второе место: первое вхождение повторённого флага или имени группы.
    pub other: Option<Span>,
    /// Ошибка не о месте в шаблоне, а о его размере: выводится одно сообщение.
    pub plain: bool,
}

impl SyntaxError {
    pub fn new(message: &str, start: usize, end: usize) -> SyntaxError {
        SyntaxError {
            message: message.to_string(),
            span: (start, end),
            other: None,
            plain: false,
        }
    }

    /// Текст ошибки с подчёркнутым местом.
    pub fn render(&self, pattern: &[char]) -> String {
        if self.plain {
            return self.message.clone();
        }
        let mut spans = vec![self.span];
        if let Some(other) = self.other {
            spans.push(other);
        }
        spans.sort_unstable();
        let mut single = Vec::new();
        let mut across = Vec::new();
        for &(start, end) in spans.iter() {
            let (line, column) = place(pattern, start);
            let (end_line, end_column) = place(pattern, end);
            if line == end_line {
                single.push((line, column, end_column));
            } else {
                across.push(format!(
                    "on line {} (column {}) through line {} (column {})",
                    line,
                    column,
                    end_line,
                    end_column.saturating_sub(1)
                ));
            }
        }
        let many_lines = pattern.contains(&'\n');
        let mut out = String::from("regex parse error:\n");
        if many_lines {
            push_repeated(&mut out, '~', 79);
            out.push('\n');
        }
        push_notated(&mut out, pattern, &single);
        if many_lines {
            push_repeated(&mut out, '~', 79);
            out.push('\n');
            if !across.is_empty() {
                out.push_str(across.join("\n").as_str());
                out.push('\n');
            }
        }
        out.push_str("error: ");
        out.push_str(self.message.as_str());
        out
    }
}

/// Строка и столбец символа с номером `at`, оба с единицы.
fn place(pattern: &[char], at: usize) -> (usize, usize) {
    let mut line = 1;
    let mut column = 1;
    for i in 0..at.min(pattern.len()) {
        if pattern[i] == '\n' {
            line += 1;
            column = 1;
        } else {
            column += 1;
        }
    }
    (line, column)
}

fn push_repeated(out: &mut String, c: char, count: usize) {
    for _ in 0..count {
        out.push(c);
    }
}

/// Строки шаблона; под строкой с ошибкой — крышки под её местом.
fn push_notated(out: &mut String, pattern: &[char], spans: &[(usize, usize, usize)]) {
    let mut text = String::new();
    for &c in pattern {
        text.push(c);
    }
    let mut count = text.lines().count();
    if text.ends_with('\n') {
        count += 1;
    }
    let width = if count <= 1 {
        0
    } else {
        count.to_string().len()
    };
    let mut number = 0;
    for line in text.lines() {
        number += 1;
        if width > 0 {
            let digits = number.to_string();
            push_repeated(out, ' ', width - digits.len().min(width));
            out.push_str(digits.as_str());
            out.push_str(": ");
        } else {
            out.push_str("    ");
        }
        out.push_str(line);
        out.push('\n');
        let mut position = 0;
        let mut noted = false;
        for &(at_line, column, end) in spans {
            if at_line != number {
                continue;
            }
            if !noted {
                push_repeated(out, ' ', if width == 0 { 4 } else { width + 2 });
                noted = true;
            }
            while position + 1 < column {
                out.push(' ');
                position += 1;
            }
            let length = end.saturating_sub(column).max(1);
            push_repeated(out, '^', length);
            position += length;
        }
        if noted {
            out.push('\n');
        }
    }
}
