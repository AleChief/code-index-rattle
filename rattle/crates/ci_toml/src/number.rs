//! Числа, даты и время.

use crate::error::Fail;
use crate::scan::{hex_digit, peek, starts};
use crate::table::Value;

fn is_digit(byte: u8) -> bool {
    byte >= b'0' && byte <= b'9'
}

/// Значение, которое начинается с цифры или знака: сначала дата, потом дробь, потом целое.
pub(crate) fn read_number(text: &str, at: &mut usize) -> Result<Value, Fail> {
    let bytes = text.as_bytes();
    let start = *at;
    match read_time_value(bytes, at) {
        Ok(value) => return Ok(Value::Time(value)),
        Err(fail) if fail.is_final => return Err(fail),
        Err(_) => *at = start,
    }
    match read_float(text, at) {
        Ok(value) => return Ok(Value::Float(value)),
        Err(fail) if fail.is_final => return Err(fail),
        Err(_) => *at = start,
    }
    Ok(Value::Int(read_int(bytes, at)?))
}

// ---- Целые

pub(crate) fn read_int(bytes: &[u8], at: &mut usize) -> Result<i64, Fail> {
    if starts(bytes, *at, b"0x") {
        return read_radix(bytes, at, 16, "hexadecimal integer");
    }
    if starts(bytes, *at, b"0o") {
        return read_radix(bytes, at, 8, "octal integer");
    }
    if starts(bytes, *at, b"0b") {
        return read_radix(bytes, at, 2, "binary integer");
    }
    let start = *at;
    skip_decimal(bytes, at)?;
    let is_negative = bytes[start] == b'-';
    let too_big = if is_negative { "small" } else { "large" };
    // Отрицательных чисел на одно больше, поэтому копим с минусом.
    let mut value = Some(0i64);
    let mut i = start;
    while i < *at {
        if is_digit(bytes[i]) {
            value = append_digit(value, 10, (bytes[i] - b'0') as i64);
        }
        i += 1;
    }
    if !is_negative {
        value = match value {
            Some(number) => number.checked_neg(),
            None => None,
        };
    }
    match value {
        Some(number) => Ok(number),
        None => Err(out_of_range(start, too_big)),
    }
}

fn append_digit(value: Option<i64>, radix: i64, digit: i64) -> Option<i64> {
    value?.checked_mul(radix)?.checked_sub(digit)
}

fn out_of_range(at: usize, how: &str) -> Fail {
    Fail::because(at, format!("number too {} to fit in target type", how)).last()
}

/// Десятичное целое со знаком: ведущий ноль возможен только один, `_` — между цифрами.
fn skip_decimal(bytes: &[u8], at: &mut usize) -> Result<(), Fail> {
    if peek(bytes, *at) == b'+' || peek(bytes, *at) == b'-' {
        *at += 1;
    }
    let first = peek(bytes, *at);
    if !is_digit(first) {
        return Err(Fail::new(*at).labeled("integer"));
    }
    *at += 1;
    if first == b'0' {
        return Ok(());
    }
    match skip_digits(bytes, at, 10) {
        Ok(()) => Ok(()),
        Err(fail) => Err(fail.labeled("integer")),
    }
}

/// Продолжение числа: цифры и `_`, за которым обязана стоять цифра.
fn skip_digits(bytes: &[u8], at: &mut usize, radix: u8) -> Result<(), Fail> {
    loop {
        let byte = peek(bytes, *at);
        if is_radix_digit(byte, radix) {
            *at += 1;
        } else if byte != b'_' {
            return Ok(());
        } else if is_radix_digit(peek(bytes, *at + 1), radix) {
            *at += 2;
        } else {
            return Err(Fail::new(*at + 1).expecting("digit").last());
        }
    }
}

fn is_radix_digit(byte: u8, radix: u8) -> bool {
    match hex_digit(byte) {
        Some(digit) => digit < radix,
        None => false,
    }
}

fn read_radix(bytes: &[u8], at: &mut usize, radix: u8, label: &'static str) -> Result<i64, Fail> {
    let start = *at;
    *at += 2;
    if !is_radix_digit(peek(bytes, *at), radix) {
        return Err(Fail::new(*at).labeled(label).last());
    }
    if let Err(fail) = skip_digits(bytes, at, radix) {
        return Err(fail.labeled(label));
    }
    let mut value = Some(0i64);
    let mut i = start + 2;
    while i < *at {
        if let Some(digit) = hex_digit(bytes[i]) {
            value = append_digit(value, radix as i64, digit as i64);
        }
        i += 1;
    }
    let number = match value {
        Some(negated) => negated.checked_neg(),
        None => None,
    };
    match number {
        Some(number) => Ok(number),
        None => Err(out_of_range(start, "large")),
    }
}

// ---- Дробные

pub(crate) fn read_float(text: &str, at: &mut usize) -> Result<f64, Fail> {
    let bytes = text.as_bytes();
    let start = *at;
    match skip_float(bytes, at) {
        Ok(()) => {}
        Err(fail) if fail.is_final => return Err(fail.labeled("floating-point number")),
        Err(_) => {
            *at = start;
            return read_special(bytes, at);
        }
    }
    let mut digits = String::new();
    let mut i = start;
    while i < *at {
        if bytes[i] != b'_' {
            digits.push(bytes[i] as char);
        }
        i += 1;
    }
    match digits.parse::<f64>() {
        // `-1e999` оригинал принимает как минус бесконечность, `1e999` — нет.
        Ok(number) if number != f64::INFINITY => Ok(number),
        _ => Err(Fail::new(start).labeled("floating-point number").last()),
    }
}

fn skip_float(bytes: &[u8], at: &mut usize) -> Result<(), Fail> {
    skip_decimal(bytes, at)?;
    if skip_exponent(bytes, at)? {
        return Ok(());
    }
    if peek(bytes, *at) != b'.' {
        return Err(Fail::new(*at));
    }
    *at += 1;
    if let Err(fail) = skip_any_digits(bytes, at) {
        return Err(fail.expecting("digit"));
    }
    skip_exponent(bytes, at)?;
    Ok(())
}

fn skip_exponent(bytes: &[u8], at: &mut usize) -> Result<bool, Fail> {
    if peek(bytes, *at) != b'e' && peek(bytes, *at) != b'E' {
        return Ok(false);
    }
    *at += 1;
    if peek(bytes, *at) == b'+' || peek(bytes, *at) == b'-' {
        *at += 1;
    }
    skip_any_digits(bytes, at)?;
    Ok(true)
}

/// Цифры после точки или порядка: здесь ведущие нули разрешены.
fn skip_any_digits(bytes: &[u8], at: &mut usize) -> Result<(), Fail> {
    if !is_digit(peek(bytes, *at)) {
        return Err(Fail::new(*at).last());
    }
    skip_digits(bytes, at, 10)
}

/// `inf` и `nan`, возможно со знаком.
fn read_special(bytes: &[u8], at: &mut usize) -> Result<f64, Fail> {
    let is_negative = peek(bytes, *at) == b'-';
    if is_negative || peek(bytes, *at) == b'+' {
        *at += 1;
    }
    if starts(bytes, *at, b"inf") {
        *at += 3;
        return Ok(if is_negative {
            -f64::INFINITY
        } else {
            f64::INFINITY
        });
    }
    if starts(bytes, *at, b"nan") {
        *at += 3;
        return Ok(f64::NAN);
    }
    Err(Fail::new(*at).labeled("floating-point number"))
}

// ---- Дата и время

/// Дата, время или дата со временем; возвращает единую запись, как печатает `toml`.
fn read_time_value(bytes: &[u8], at: &mut usize) -> Result<String, Fail> {
    let start = *at;
    let mut out = String::new();
    match read_date(bytes, at, &mut out) {
        Ok(()) => {}
        Err(fail) if fail.is_final => return Err(fail.labeled("date-time")),
        Err(_) => {
            *at = start;
            out.clear();
            return match read_time(bytes, at, &mut out) {
                Ok(()) => Ok(out),
                Err(fail) => Err(fail.labeled("time")),
            };
        }
    }
    let delimiter = peek(bytes, *at);
    if delimiter != b'T' && delimiter != b't' && delimiter != b' ' {
        return Ok(out);
    }
    let mut next = *at + 1;
    let mut time = String::new();
    match read_time(bytes, &mut next, &mut time) {
        Ok(()) => {}
        Err(fail) if fail.is_final => return Err(fail.labeled("date-time")),
        // Дальше не время: `2024-01-01 # комментарий`.
        Err(_) => return Ok(out),
    }
    out.push('T');
    out.push_str(time.as_str());
    *at = next;
    read_offset(bytes, at, &mut out)?;
    Ok(out)
}

/// Число ровно из `count` цифр. Место отказа — начало числа.
fn read_fixed(bytes: &[u8], at: &mut usize, count: usize) -> Result<u32, Fail> {
    let start = *at;
    let mut value = 0u32;
    let mut i = 0;
    while i < count {
        let byte = peek(bytes, start + i);
        if !is_digit(byte) {
            return Err(Fail::new(start));
        }
        value = value * 10 + (byte - b'0') as u32;
        i += 1;
    }
    *at = start + count;
    Ok(value)
}

fn read_pair(bytes: &[u8], at: &mut usize, least: u32, most: u32) -> Result<u32, Fail> {
    let start = *at;
    let value = read_fixed(bytes, at, 2)?;
    if value < least || value > most {
        return Err(bad_range(start));
    }
    Ok(value)
}

fn bad_range(at: usize) -> Fail {
    Fail::because(at, "value is out of range".to_string())
}

fn read_mark(bytes: &[u8], at: &mut usize, mark: u8) -> Result<(), Fail> {
    if peek(bytes, *at) != mark {
        return Err(Fail::new(*at));
    }
    *at += 1;
    Ok(())
}

fn push_pair(out: &mut String, value: u32) {
    out.push((b'0' + (value / 10 % 10) as u8) as char);
    out.push((b'0' + (value % 10) as u8) as char);
}

fn read_date(bytes: &[u8], at: &mut usize, out: &mut String) -> Result<(), Fail> {
    let year = read_fixed(bytes, at, 4)?;
    read_mark(bytes, at, b'-')?;
    // За годом и дефисом может идти только дата.
    match read_month_and_day(bytes, at, year, out) {
        Ok(()) => Ok(()),
        Err(fail) => Err(fail.last()),
    }
}

fn read_month_and_day(
    bytes: &[u8],
    at: &mut usize,
    year: u32,
    out: &mut String,
) -> Result<(), Fail> {
    let month = read_pair(bytes, at, 1, 12)?;
    read_mark(bytes, at, b'-')?;
    let day_start = *at;
    let day = read_pair(bytes, at, 1, 31)?;
    let is_leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        2 if is_leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    if day > days {
        return Err(bad_range(day_start));
    }
    push_pair(out, year / 100);
    push_pair(out, year % 100);
    out.push('-');
    push_pair(out, month);
    out.push('-');
    push_pair(out, day);
    Ok(())
}

fn read_time(bytes: &[u8], at: &mut usize, out: &mut String) -> Result<(), Fail> {
    let hour = read_pair(bytes, at, 0, 23)?;
    read_mark(bytes, at, b':')?;
    push_pair(out, hour);
    // За часом и двоеточием может идти только время.
    match read_minute_and_second(bytes, at, out) {
        Ok(()) => Ok(()),
        Err(fail) => Err(fail.last()),
    }
}

fn read_minute_and_second(bytes: &[u8], at: &mut usize, out: &mut String) -> Result<(), Fail> {
    let minute = read_pair(bytes, at, 0, 59)?;
    read_mark(bytes, at, b':')?;
    let second = read_pair(bytes, at, 0, 60)?;
    out.push(':');
    push_pair(out, minute);
    out.push(':');
    push_pair(out, second);
    if peek(bytes, *at) != b'.' || !is_digit(peek(bytes, *at + 1)) {
        return Ok(());
    }
    // Доли секунды: не больше девяти знаков, без нулей на конце.
    let start = *at + 1;
    *at = start;
    while is_digit(peek(bytes, *at)) {
        *at += 1;
    }
    let mut end = (*at).min(start + 9);
    while end > start && bytes[end - 1] == b'0' {
        end -= 1;
    }
    let mut i = start;
    while i < end {
        if i == start {
            out.push('.');
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    Ok(())
}

/// Сдвиг от UTC, если он есть: `Z` или `+03:00`.
fn read_offset(bytes: &[u8], at: &mut usize, out: &mut String) -> Result<(), Fail> {
    let sign = peek(bytes, *at);
    if sign == b'Z' || sign == b'z' {
        *at += 1;
        out.push('Z');
        return Ok(());
    }
    if sign != b'+' && sign != b'-' {
        return Ok(());
    }
    *at += 1;
    match read_offset_time(bytes, at) {
        Ok((hours, minutes)) => {
            // `-00:00` сохраняет только величину: ноль всегда с плюсом.
            let is_zero = hours == 0 && minutes == 0;
            out.push(if sign == b'-' && !is_zero { '-' } else { '+' });
            push_pair(out, hours);
            out.push(':');
            push_pair(out, minutes);
            Ok(())
        }
        Err(fail) => Err(fail.labeled("time offset").last()),
    }
}

fn read_offset_time(bytes: &[u8], at: &mut usize) -> Result<(u32, u32), Fail> {
    let hours = read_pair(bytes, at, 0, 23)?;
    read_mark(bytes, at, b':')?;
    let minutes = read_pair(bytes, at, 0, 59)?;
    Ok((hours, minutes))
}
