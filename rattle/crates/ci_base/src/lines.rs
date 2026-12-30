//! Перевод смещений в байтах в номера строк. Сам счёт — в `ci_proved`, там доказано, что номер верен.

/// Начала строк. `line_of` работает за O(log n).
#[derive(Debug, Clone, Default)]
pub struct LineIndex {
    starts: Vec<usize>,
}

impl LineIndex {
    pub fn new(source: &str) -> LineIndex {
        LineIndex {
            starts: ci_proved::line_starts(source.as_bytes()),
        }
    }

    /// Смещение начала строки с номером `line` от единицы. За концом — начало последней.
    pub fn start_of(&self, line: usize) -> usize {
        match self.starts.get(line.saturating_sub(1)) {
            Some(start) => *start,
            None => match self.starts.last() {
                Some(start) => *start,
                None => 0,
            },
        }
    }

    /// 1-based номер строки, в которой лежит байт `offset`.
    pub fn line_of(&self, offset: usize) -> usize {
        ci_proved::line_at(self.starts.as_slice(), offset)
    }
}
