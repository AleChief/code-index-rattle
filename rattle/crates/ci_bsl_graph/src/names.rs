//! Сравнение имён 1С.

/// Выгрузка с macOS хранит `й` в именах файлов двумя символами.
pub use ci_bsl_parts::nfc::nfc;

/// Символ идентификатора 1С. Русские и латинские буквы узнаются без таблиц Юникода:
/// проверка идёт по каждому символу каждого модуля.
pub fn is_word(c: char) -> bool {
    match c {
        '0'..='9' | 'A'..='Z' | 'a'..='z' | '_' | 'А'..='я' | 'Ё' | 'ё' => true,
        '\0'..='\u{7f}' => false,
        _ => c.is_alphanumeric(),
    }
}

/// Строчная буква для ASCII и русского алфавита; `None` — нужна таблица Юникода.
fn lower_char(c: char) -> Option<char> {
    match c {
        'A'..='Z' => Some(c.to_ascii_lowercase()),
        'А'..='Я' => char::from_u32(c as u32 + 32),
        'Ё' => Some('ё'),
        '\0'..='\u{7f}' | 'а'..='я' | 'ё' => Some(c),
        _ => None,
    }
}

/// То же, что `str::to_lowercase`, но быстрее на обычных именах.
pub fn lower(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match lower_char(c) {
            Some(low) => out.push(low),
            None => return text.to_lowercase(),
        }
    }
    out
}

/// Символы `from..to` строчными.
pub fn lower_slice(chars: &[char], from: usize, to: usize) -> String {
    let mut out = String::new();
    let mut i = from;
    while i < to {
        match lower_char(chars[i]) {
            Some(low) => out.push(low),
            None => return slice(chars, from, to).to_lowercase(),
        }
        i += 1;
    }
    out
}

/// Символы `from..to` одной строкой.
pub fn slice(chars: &[char], from: usize, to: usize) -> String {
    let mut text = String::new();
    let mut i = from;
    while i < to {
        text.push(chars[i]);
        i += 1;
    }
    text
}

/// Непустое имя из символов идентификатора.
pub fn is_name(text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    for c in text.chars() {
        if !is_word(c) {
            return false;
        }
    }
    true
}

/// Ключ имени: в 1С регистр не значим.
pub fn name_key(name: &str) -> String {
    lower(nfc(name).as_str())
}
