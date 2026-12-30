//! Чтение сообщений: одно на строку.

use std::io::{self, BufRead, ErrorKind, StdinLock};

/// Предел длины одной строки. Запросы MCP — единицы килобайт, а разобранный JSON
/// занимает в памяти на порядок больше текста.
pub const MAX_LINE: usize = 16 * 1024 * 1024;

pub enum Line {
    /// Строка без перевода строки; последняя может кончаться концом ввода.
    Bytes(Vec<u8>),
    /// Строка длиннее `MAX_LINE`: она прочитана до конца и выброшена.
    TooLong,
    End,
}

pub fn read_line(input: &mut StdinLock<'static>) -> io::Result<Line> {
    let mut line: Vec<u8> = Vec::new();
    let mut is_started = false;
    let mut is_too_long = false;
    loop {
        let mut is_finished = false;
        let used = match input.fill_buf() {
            Ok(chunk) => {
                let mut end = 0;
                while end < chunk.len() && chunk[end] != b'\n' {
                    end += 1;
                }
                if line.len() + end > MAX_LINE {
                    is_too_long = true;
                    line = Vec::new();
                }
                if !is_too_long {
                    line.extend_from_slice(&chunk[..end]);
                }
                if end < chunk.len() {
                    is_finished = true;
                    end + 1
                } else {
                    end
                }
            }
            Err(error) => {
                if error.kind() == ErrorKind::Interrupted {
                    continue;
                }
                return Err(error);
            }
        };
        input.consume(used);
        if used == 0 && !is_started {
            return Ok(Line::End);
        }
        is_started = true;
        if is_finished || used == 0 {
            return Ok(if is_too_long {
                Line::TooLong
            } else {
                Line::Bytes(line)
            });
        }
    }
}
