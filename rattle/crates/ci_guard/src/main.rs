//! Программа `code-index-guard`. Ключи — в любом порядке:
//!   - `--list-roots` — напечатать список каталогов для хука SessionStart, stdin не читать;
//!   - `--mcp-prefix ПРЕФИКС` — как у клиента начинаются имена инструментов code-index.

use std::io::{self, Read, Write};
use std::time::Instant;

/// Ввод больше этого — не вызов инструмента, а память не бесконечна: её нехватка тоже
/// завершила бы процесс с ненулевым кодом.
const MAX_INPUT: usize = 64 * 1024 * 1024;

fn main() {
    let started = Instant::now();
    let mut is_listing = false;
    let mut prefix = String::new();
    // `args()` паникует, если аргумент не в UTF-8.
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_string_lossy().as_ref() {
            "--list-roots" => is_listing = true,
            "--mcp-prefix" => {
                prefix = match args.next() {
                    Some(value) => value.to_string_lossy().to_string(),
                    None => String::new(),
                };
            }
            _ => {}
        }
    }
    let input = if is_listing { None } else { read_input() };
    let config = ci_guard::config::load();
    let answer = match &input {
        _ if is_listing => ci_guard::roots_context(&config, prefix.as_str(), started),
        Some(input) => ci_guard::answer(&config, input.as_str(), prefix.as_str(), started),
        None => None,
    };
    if let Some(mut line) = answer {
        line.push('\n');
        // `println!` паникует, если читатель закрыл свой конец.
        let _ = io::stdout().write_all(line.as_bytes());
    }
}

/// Весь stdin. Слишком длинный тоже дочитывается, чтобы не оборвать пишущего.
fn read_input() -> Option<String> {
    let mut input = io::stdin().lock();
    let mut bytes: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 16_384];
    let mut is_too_long = false;
    loop {
        match input.read(&mut chunk) {
            Ok(0) => break,
            Ok(size) if bytes.len() + size <= MAX_INPUT => bytes.extend_from_slice(&chunk[..size]),
            Ok(_) => is_too_long = true,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
    if is_too_long {
        None
    } else {
        String::from_utf8(bytes).ok()
    }
}
