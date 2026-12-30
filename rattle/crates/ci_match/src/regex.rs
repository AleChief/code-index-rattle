//! Регулярные выражения с синтаксисом и поведением крейта `regex`.

use crate::error::SyntaxError;
use crate::exec::{self, Cache};
use crate::program::{self, Program};
use crate::syntax::{self, Flags};

/// Собранное выражение. Захватов нет: группы влияют только на разбор.
#[derive(Debug, Clone)]
pub struct Regex {
    pattern: String,
    program: Program,
}

impl Regex {
    pub fn new(pattern: &str) -> Result<Regex, String> {
        Regex::with_options(pattern, false, false)
    }

    /// `multi_line` и `ignore_case` — режимы `m` и `i`, включённые с начала шаблона,
    /// как у `RegexBuilder` в оригинале.
    pub fn with_options(
        pattern: &str,
        multi_line: bool,
        ignore_case: bool,
    ) -> Result<Regex, String> {
        let chars: Vec<char> = pattern.chars().collect();
        let tree = match syntax::parse(&chars, Flags::new(multi_line, ignore_case)) {
            Ok(tree) => tree,
            Err(error) => {
                let error: SyntaxError = error;
                return Err(error.render(&chars));
            }
        };
        let program = program::compile(&tree)?;
        Ok(Regex {
            pattern: pattern.to_string(),
            program,
        })
    }

    pub fn as_str(&self) -> &str {
        self.pattern.as_str()
    }

    pub fn is_match(&self, text: &str) -> bool {
        exec::is_match(&self.program, &mut Cache::default(), text, 0)
    }

    /// Самое левое совпадение, начинающееся не раньше байта `start`: (начало, конец).
    pub fn find_at(&self, text: &str, start: usize) -> Option<(usize, usize)> {
        exec::find(&self.program, &mut Cache::default(), text, start)
    }

    /// Поисковик с памятью между вызовами — для прохода по многим строкам и файлам.
    pub fn searcher(&self) -> Searcher {
        Searcher {
            program: self.program.clone(),
            cache: Cache::default(),
        }
    }
}

/// То же выражение, но рабочая память и таблица ДКА живут между вызовами.
#[derive(Debug, Clone)]
pub struct Searcher {
    program: Program,
    cache: Cache,
}

impl Searcher {
    pub fn is_match(&mut self, text: &str) -> bool {
        exec::is_match(&self.program, &mut self.cache, text, 0)
    }

    pub fn find_at(&mut self, text: &str, start: usize) -> Option<(usize, usize)> {
        exec::find(&self.program, &mut self.cache, text, start)
    }
}

/// Экранирует текст так, чтобы шаблон совпадал с ним буквально; замена `regex::escape`.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(
            c,
            '\\' | '.'
                | '+'
                | '*'
                | '?'
                | '('
                | ')'
                | '|'
                | '['
                | ']'
                | '{'
                | '}'
                | '^'
                | '$'
                | '#'
                | '&'
                | '-'
                | '~'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}
