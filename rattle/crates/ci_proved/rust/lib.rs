// Сделано scripts/plain-rust.py из src/lib.rt, правьте его.

//! Функции порта, у которых доказана правильность ответа, а не только безопасность памяти.
//! Условие `ensures` проверяет Rattle при сборке; словарь условий — в `specs/Lib.antt`.
//! Для обычного `cargo` тот же код без условий лежит в `rust/lib.rs`, его делает `scripts/plain-rust.py`.

/// Дописывает число в виде LEB128: по семь бит, младшие впереди.
pub fn put_number(out: &mut Vec<u8>, value: u64) {
    let mut rest = value;
    while rest >= 128 {
        out.push((rest % 128) as u8 + 128);
        rest /= 128;
    }
    out.push(rest as u8);
}

/// Читает число с места `start`: само число и место после него.
/// `None` — данные оборваны или число не помещается в 64 бита.
pub fn take_number(bytes: &[u8], start: usize) -> Option<(u64, usize)> {
    let mut at = start;
    let mut value = 0u64;
    let mut place = 1u64;
    while at < bytes.len() {
        let byte = bytes[at];
        let digit = (byte % 128) as u64;
        at += 1;
        if place == 9223372036854775808 && digit > 1 {
            return None;
        }
        value += digit * place;
        if byte < 128 {
            return Some((value, at));
        }
        if place == 9223372036854775808 {
            return None;
        }
        place *= 128;
    }
    None
}

/// Читает цифры с места `start`, пока они идут: число и место после него. Цифры — как в шестнадцатеричной
/// записи, но меньше `base`. `None` — число не помещается в 64 бита.
pub fn take_digits(text: &[u8], start: usize, base: u64) -> Option<(u64, usize)> {
    let mut at = start;
    let mut value = 0u64;
    while at < text.len() {
        let digit = hex_value(text[at]) as u64;
        if digit >= base {
            break;
        }
        if value > (u64::MAX - digit) / base {
            return None;
        }
        value = value * base + digit;
        at += 1;
    }
    Some((value, at))
}

/// Начала строк: ноль и место за каждым переводом строки.
pub fn line_starts(source: &[u8]) -> Vec<usize> {
    let mut starts = Vec::new();
    starts.push(0);
    let mut at = 0;
    while at < source.len() {
        let byte = source[at];
        at += 1;
        if byte == 10 {
            starts.push(at);
        }
    }
    starts
}

/// Номер строки с единицы, в которой лежит байт `offset`: на один больше числа переводов строки перед ним.
/// `starts` — ответ `line_starts`. Двоичный поиск.
pub fn line_at(starts: &[usize], offset: usize) -> usize {
    let mut low = 0;
    let mut high = starts.len();
    while low < high {
        let middle = low + (high - low) / 2;
        if starts[middle] <= offset {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    low
}

/// Страница набора из `total` записей, которую просят со смещения `offset` и не длиннее `want`: место первой записи,
/// место за последней и есть ли записи дальше. Этим окном режут выдачу все инструменты со страницами.
pub fn window(total: usize, offset: usize, want: usize) -> (usize, usize, bool) {
    let from = if offset < total { offset } else { total };
    let to = if want < total - from {
        from + want
    } else {
        total
    };
    (from, to, to < total)
}

/// Список из `len` записей укорачивают до `keep`: сколько записей останется и отметка, что список обрезан.
pub fn cut(len: usize, keep: usize) -> (usize, bool) {
    if keep < len {
        (keep, true)
    } else {
        (len, false)
    }
}

/// Список из `len` записей укорачивают вдвое, но не меньше чем до `floor` записей: сколько останется и отметка обрезки.
pub fn halve(len: usize, floor: usize) -> (usize, bool) {
    let half = len / 2;
    let keep = if half < floor { floor } else { half };
    if keep < len {
        (keep, true)
    } else {
        (len, false)
    }
}

/// Можно ли отвечать по индексу папки. `phase` — состояние папки: 0 готова, 1 индекс новый, а данные языка (граф вызовов,
/// метаданные 1С) ещё досчитываются, 2 применяются изменения, 3 открывается, 4 первое построение, 5 ждёт очереди или убрана
/// из настроек, 6 ошибка. `step` — что нужно инструменту: 0 только индекс, 1 и данные языка. Иначе инструмент отвечает
/// «индексируется» или ошибкой, но не «не найдено».
pub fn may_answer(phase: u8, step: u8) -> bool {
    phase == 0 || (phase == 1 && step == 0)
}

/// Совпадает ли маска с текстом. Маска уже разобрана на знаки: `stars[i]` — знак `i` звёздочка (забирает сколько
/// угодно знаков текста, и ни одного тоже), иначе он забирает ровно один знак, и `fits[i][j]` говорит, подходит ли ему
/// знак `j` текста. `n` — длина текста. Ответ считается по рядам с конца маски: `row[j]` — совпадает ли остаток маски
/// с остатком текста от места `j`.
pub fn glob(stars: &[bool], fits: &[Vec<bool>], n: usize) -> bool {
    let mut row: Vec<bool> = Vec::new();
    while row.len() < n {
        row.push(false);
    }
    row.push(true);
    let mut i = stars.len();
    while i > 0 {
        i -= 1;
        if stars[i] {
            let mut at = n;
            while at > 0 {
                at -= 1;
                let here = row[at];
                let later = row[at + 1];
                row[at] = here | later;
            }
        } else {
            let mut at = 0;
            while at < n {
                let mut fit = false;
                if i < fits.len() && at < fits[i].len() {
                    fit = fits[i][at];
                }
                let later = row[at + 1];
                row[at] = fit & later;
                at += 1;
            }
            row[n] = false;
        }
    }
    row[0]
}

/// Совпадение маски `globset`, разобранной на единицы: `kinds[i]` — вид единицы `i`. 1 — звёздочка (сколько угодно байтов
/// пути, и ни одного тоже); 0 — ровно один байт, и `fits[i][j]` говорит, подходит ли ему байт `j`; 2 и больше — пропуск:
/// ничего или любые байты, последний из которых подходит (`fits[i]` отмечает `/`), так устроены `**/` и `/**/`.
/// `n` — длина пути. Ряды считаются с конца маски, как в `glob`.
pub fn units(kinds: &[u8], fits: &[Vec<bool>], n: usize) -> bool {
    let mut row: Vec<bool> = Vec::new();
    while row.len() < n {
        row.push(false);
    }
    row.push(true);
    let mut i = kinds.len();
    while i > 0 {
        i -= 1;
        if kinds[i] == 1 {
            let mut at = n;
            while at > 0 {
                at -= 1;
                let here = row[at];
                let later = row[at + 1];
                row[at] = here | later;
            }
        } else if kinds[i] == 0 {
            let mut at = 0;
            while at < n {
                let mut fit = false;
                if i < fits.len() && at < fits[i].len() {
                    fit = fits[i][at];
                }
                let later = row[at + 1];
                row[at] = fit & later;
                at += 1;
            }
            row[n] = false;
        } else {
            let mut later = false;
            let mut after = row[n];
            let mut at = n;
            while at > 0 {
                at -= 1;
                let mut fit = false;
                if i < fits.len() && at < fits[i].len() {
                    fit = fits[i][at];
                }
                later = (fit & after) | later;
                let here = row[at];
                row[at] = here | later;
                after = here;
            }
        }
    }
    row[0]
}

/// Путь по графу вызовов: шаг `k` идёт из узла `froms[k]` в узел `tos[k]`. Путь годен, если в нём не больше `most` шагов,
/// первый начинается в `start`, а каждый следующий — там, где кончился прежний.
pub fn linked(froms: &[usize], tos: &[usize], start: usize, most: usize) -> bool {
    if froms.len() != tos.len() || froms.len() > most {
        return false;
    }
    let mut at = start;
    let mut k = 0;
    while k < froms.len() {
        if froms[k] != at {
            return false;
        }
        at = tos[k];
        k += 1;
    }
    true
}

/// Рёбра дерева вызовов: ребро `i` уровня `depths[i]` идёт из узла `froms[i]` в узел `tos[i]`, `parents[i]` — номер ребра,
/// на котором оно висит. Отметка ребра: уровень от 1 до `most`; ребро уровня 1 идёт из корня `root`, ребро уровня `d` —
/// из узла, в который ведёт его ребро-родитель: оно раньше по списку и на уровне `d - 1`. Так все отмеченные рёбра висят
/// на корне.
pub fn levels(
    depths: &[usize],
    froms: &[usize],
    tos: &[usize],
    parents: &[usize],
    root: usize,
    most: usize,
) -> Vec<bool> {
    let mut out: Vec<bool> = Vec::new();
    let mut i = 0;
    while i < depths.len() {
        let d = depths[i];
        let mut f = 0;
        if i < froms.len() {
            f = froms[i];
        }
        let mut ok = false;
        if 1 <= d && d <= most {
            if d == 1 {
                ok = f == root;
            } else {
                let mut p = 0;
                if i < parents.len() {
                    p = parents[i];
                }
                if p < i {
                    let mut t = 0;
                    if p < tos.len() {
                        t = tos[p];
                    }
                    ok = depths[p] == d - 1 && t == f;
                }
            }
        }
        out.push(ok);
        i += 1;
    }
    out
}

/// Места записей, прошедших отбор: `passed[i]` — прошла ли запись `i`. Места идут по возрастанию.
pub fn chosen(passed: &[bool]) -> Vec<usize> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < passed.len() {
        if passed[at] {
            out.push(at);
        }
        at += 1;
    }
    out
}

/// Решение о значении одного аргумента инструмента. `kind` — что объявлено: 0 обязательная строка, 1 строка или null,
/// 2 целое от нуля или null, 3 целое или null, 4 логическое или null, 5 логическое, без которого берётся `false`,
/// 6 список или null; другого объявления нет, и под него не подходит ни одно значение.
/// `got` — что пришло: 0 ключа нет, 1 null, 2 логическое, 3 целое, 4 дробное, 5 строка, 6 список, 7 объект;
/// `negative` — пришло отрицательное целое. Ответ: 0 взять переданное значение, 1 взять значение по умолчанию,
/// 2 отказ: не тот тип, 3 отказ: отрицательное число, 4 отказ: нет обязательного параметра.
pub fn judge(kind: u8, got: u8, negative: bool) -> u8 {
    if got == 0 {
        if kind == 0 {
            return 4;
        }
        return 1;
    }
    if got == 1 {
        if kind == 0 || kind == 5 {
            return 2;
        }
        return 1;
    }
    if got != declared(kind) {
        return 2;
    }
    if kind == 2 && negative {
        return 3;
    }
    0
}

/// Вид значения, которого ждёт объявление `kind`: строка, целое, логическое или список.
fn declared(kind: u8) -> u8 {
    if kind <= 1 {
        5
    } else if kind <= 3 {
        3
    } else if kind <= 5 {
        2
    } else if kind == 6 {
        6
    } else {
        8
    }
}

/// 64-разрядная сумма страницы файла индекса. Слова по восемь байтов, младший байт впереди; хвост короче
/// восьми байтов — одно число, старший байт впереди. `seed` — номер страницы.
/// `detects`: другие байты той же длины, которые отличаются только внутри одного слова, дают другую сумму.
pub fn checksum(bytes: &[u8], seed: u64) -> u64 {
    let len = bytes.len();
    let mut sum = (seed ^ len as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let words = len / 8;
    let mut i = 0;
    while i < words {
        let at = i * 8;
        let word = bytes[at] as u64
            + (bytes[at + 1] as u64) * 256
            + (bytes[at + 2] as u64) * 65536
            + (bytes[at + 3] as u64) * 16777216
            + (bytes[at + 4] as u64) * 4294967296
            + (bytes[at + 5] as u64) * 1099511627776
            + (bytes[at + 6] as u64) * 281474976710656
            + (bytes[at + 7] as u64) * 72057594037927936;
        sum = (sum ^ word).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        sum = sum ^ (sum >> 32);
        i += 1;
    }
    let mut last = 0u64;
    let mut at = words * 8;
    while at < len {
        last = last * 256 + bytes[at] as u64;
        at += 1;
    }
    sum = (sum ^ last).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    sum ^ (sum >> 32)
}

/// Число аргумента в его границах `low..=high`: меньше нижней — нижняя, больше верхней — верхняя, иначе само число.
/// Так поступает оригинал 1.29.0, а применённое значение инструмент показывает в ответе.
pub fn bound(value: i64, low: i64, high: i64) -> i64 {
    if value < low {
        low
    } else if high < value {
        high
    } else {
        value
    }
}

/// То же для размеров: число в границах `low..=high`.
pub fn bound_size(value: usize, low: usize, high: usize) -> usize {
    if value < low {
        low
    } else if high < value {
        high
    } else {
        value
    }
}

/// Место значения в перечне допустимых; `None` — его там нет.
pub fn listed(value: &str, allowed: &[&str]) -> Option<usize> {
    let mut at = 0;
    while at < allowed.len() {
        if allowed[at] == value {
            return Some(at);
        }
        at += 1;
    }
    None
}

/// Дописывает текст строкой JSON в кавычках. Экранируются только кавычка, обратная черта и знаки до пробела,
/// поэтому в записи никогда нет перевода строки.
pub fn put_text(out: &mut String, text: &str) {
    let bytes = text.as_bytes();
    out.push('"');
    // Экранируются только знаки ASCII, поэтому срезы идут по границам знаков.
    let mut start = 0;
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        if byte >= 32 && byte != 34 && byte != 92 {
            at += 1;
            continue;
        }
        out.push_str(&text[start..at]);
        put_escaped(out, byte);
        at += 1;
        start = at;
    }
    out.push_str(&text[start..]);
    out.push('"');
}

fn put_escaped(out: &mut String, byte: u8) {
    match byte {
        34 => out.push_str("\\\""),
        92 => out.push_str("\\\\"),
        8 => out.push_str("\\b"),
        12 => out.push_str("\\f"),
        10 => out.push_str("\\n"),
        13 => out.push_str("\\r"),
        9 => out.push_str("\\t"),
        _ => {
            out.push_str("\\u00");
            out.push(digit(byte / 16));
            out.push(digit(byte % 16));
        }
    }
}

fn digit(value: u8) -> char {
    if value < 10 {
        (48 + value) as char
    } else {
        (87 + value) as char
    }
}

/// Читает строку JSON: `start` — место за открывающей кавычкой. Ответ — текст и место за закрывающей.
/// Отказ называет причину и место.
pub fn take_text(text: &str, start: usize) -> Result<(String, usize), (&'static str, usize)> {
    let bytes = text.as_bytes();
    if !text.is_char_boundary(start) {
        return Err(("expected a character", start));
    }
    let mut value = String::new();
    // Обратная черта и кавычка — знаки ASCII, поэтому срезы идут по границам знаков.
    let mut from = start;
    let mut at = start;
    while at < bytes.len() {
        let byte = bytes[at];
        if byte == 34 {
            value.push_str(&text[from..at]);
            return Ok((value, at + 1));
        }
        if byte < 32 {
            return Err((
                "control character (\\u0000-\\u001F) found while parsing a string",
                at,
            ));
        }
        if byte != 92 {
            at += 1;
            continue;
        }
        value.push_str(&text[from..at]);
        match take_sign(bytes, at + 1) {
            Ok((sign, size)) => {
                value.push(sign);
                at += 1 + size;
                from = at;
            }
            Err(trouble) => return Err(trouble),
        }
    }
    Err((CUT_OFF, bytes.len()))
}

const CUT_OFF: &str = "EOF while parsing a string";
const LONE: &str = "lone leading surrogate in hex escape";

/// Знак, записанный после обратной черты, и сколько байтов занимает запись без неё.
fn take_sign(bytes: &[u8], at: usize) -> Result<(char, usize), (&'static str, usize)> {
    if at >= bytes.len() {
        return Err((CUT_OFF, bytes.len()));
    }
    let byte = bytes[at];
    if let Some(sign) = short_sign(byte) {
        return Ok((sign, 1));
    }
    if byte != 117 {
        return Err(("invalid escape", at));
    }
    let high = match take_hex(bytes, at + 1) {
        Ok(high) => high,
        Err(trouble) => return Err(trouble),
    };
    if high < 55296 || high >= 57344 {
        return match char::from_u32(high) {
            Some(sign) => Ok((sign, 5)),
            None => Err((LONE, at + 4)),
        };
    }
    if high >= 56320 {
        return Err((LONE, at + 4));
    }
    // Старшая половина знака: за ней обязана идти младшая.
    if at + 5 >= bytes.len() {
        return Err((CUT_OFF, bytes.len()));
    }
    if bytes[at + 5] != 92 {
        return Err(("unexpected end of hex escape", at + 5));
    }
    if at + 6 >= bytes.len() {
        return Err((CUT_OFF, bytes.len()));
    }
    if bytes[at + 6] != 117 {
        return Err(("unexpected end of hex escape", at + 6));
    }
    let low = match take_hex(bytes, at + 7) {
        Ok(low) => low,
        Err(trouble) => return Err(trouble),
    };
    if low < 56320 || low >= 57344 {
        return Err((LONE, at + 10));
    }
    match char::from_u32(65536 + (high - 55296) * 1024 + (low - 56320)) {
        Some(sign) => Ok((sign, 11)),
        None => Err((LONE, at + 10)),
    }
}

/// Знаки, у которых есть запись из одной буквы.
fn short_sign(byte: u8) -> Option<char> {
    match byte {
        34 => Some('"'),
        92 => Some('\\'),
        47 => Some('/'),
        98 => Some('\u{8}'),
        102 => Some('\u{c}'),
        110 => Some('\n'),
        114 => Some('\r'),
        116 => Some('\t'),
        _ => None,
    }
}

/// Четыре шестнадцатеричные цифры с места `at`.
fn take_hex(bytes: &[u8], at: usize) -> Result<u32, (&'static str, usize)> {
    if bytes.len() - at < 4 {
        return Err((CUT_OFF, bytes.len()));
    }
    let first = hex_value(bytes[at]);
    let second = hex_value(bytes[at + 1]);
    let third = hex_value(bytes[at + 2]);
    let fourth = hex_value(bytes[at + 3]);
    if first > 15 || second > 15 || third > 15 || fourth > 15 {
        return Err(("invalid escape", at + 3));
    }
    Ok(first * 4096 + second * 256 + third * 16 + fourth)
}

/// Значение шестнадцатеричной цифры; 16 — это не цифра.
fn hex_value(byte: u8) -> u32 {
    if byte >= 48 && byte <= 57 {
        return (byte - 48) as u32;
    }
    if byte >= 97 && byte <= 102 {
        return (byte - 87) as u32;
    }
    if byte >= 65 && byte <= 70 {
        return (byte - 55) as u32;
    }
    16
}
