//! Компактная печать JSON, посимвольно как у `serde_json::to_string`. Строки пишет `ci_proved::put_text`: доказано,
//! что запись верна и переводов строки в ней нет. По ним делятся сообщения MCP.

use crate::Json;

/// Начатый массив или объект и номер следующего элемента в нём.
struct Open<'a> {
    value: &'a Json,
    next: usize,
}

/// Обход идёт на своём стеке: глубина собранного в коде значения ничем не ограничена.
pub fn value(out: &mut String, root: &Json) {
    let mut stack: Vec<Open<'_>> = Vec::new();
    if start(out, root) {
        stack.push(Open {
            value: root,
            next: 0,
        });
    }
    while let Some(open) = stack.pop() {
        let container = open.value;
        let i = open.next;
        let child = match container {
            Json::Array(items) => {
                if i >= items.len() {
                    out.push(']');
                    continue;
                }
                if i > 0 {
                    out.push(',');
                }
                &items[i]
            }
            Json::Object(fields) => {
                if i >= fields.len() {
                    out.push('}');
                    continue;
                }
                if i > 0 {
                    out.push(',');
                }
                ci_proved::put_text(out, fields[i].0.as_str());
                out.push(':');
                &fields[i].1
            }
            _ => continue,
        };
        stack.push(Open {
            value: container,
            next: i + 1,
        });
        if start(out, child) {
            stack.push(Open {
                value: child,
                next: 0,
            });
        }
    }
}

/// Печатает простое значение целиком, а у массива и объекта — только открывающую
/// скобку, и тогда возвращает `true`.
fn start(out: &mut String, value: &Json) -> bool {
    match value {
        Json::Null => out.push_str("null"),
        Json::Bool(true) => out.push_str("true"),
        Json::Bool(false) => out.push_str("false"),
        Json::Int(number) => out.push_str(number.to_string().as_str()),
        Json::Float(number) => float(out, *number),
        Json::String(text) => ci_proved::put_text(out, text.as_str()),
        Json::Array(_) => {
            out.push('[');
            return true;
        }
        Json::Object(_) => {
            out.push('{');
            return true;
        }
    }
    false
}

/// Кратчайшая запись, которая читается обратно в то же число.
fn float(out: &mut String, number: f64) {
    if !number.is_finite() {
        out.push_str("null");
        return;
    }
    // `{:e}` даёт кратчайшие цифры: `-1.234e-7`. Остаётся расставить их, как `serde_json`.
    let text = format!("{:e}", number);
    let bytes = text.as_bytes();
    let mut digits: Vec<u8> = Vec::new();
    let mut exponent = 0i32;
    let mut is_small = false;
    let mut in_exponent = false;
    for &byte in bytes {
        match byte {
            b'e' => in_exponent = true,
            b'-' if in_exponent => is_small = true,
            b'-' => out.push('-'),
            b'0'..=b'9' if in_exponent => {
                exponent = exponent
                    .saturating_mul(10)
                    .saturating_add((byte - b'0') as i32)
            }
            b'0'..=b'9' => digits.push(byte),
            _ => {}
        }
    }
    if is_small {
        exponent = -exponent;
    }
    settle_tie(&mut digits, exponent, number.abs());
    place_point(out, digits.as_slice(), exponent);
}

/// Если число лежит ровно посередине двух кратчайших записей, `serde_json` берёт
/// ту, что кончается чётной цифрой, а `{:e}` — большую: 2^-25 = 2.98023223876953125e-8.
/// `decimal_exponent` — порядок первой цифры, `number` не отрицательно.
fn settle_tie(digits: &mut Vec<u8>, decimal_exponent: i32, number: f64) {
    let bits = number.to_bits();
    let exponent_bits = bits >> 52;
    let mut mantissa = bits & ((1u64 << 52) - 1);
    let mut exponent = -1074i64;
    if exponent_bits > 0 {
        mantissa |= 1u64 << 52;
        exponent = exponent_bits as i64 - 1075;
    }
    while mantissa != 0 && mantissa % 2 == 0 {
        mantissa /= 2;
        exponent += 1;
    }
    // У целых такой середины не бывает: она нечётна, а их шаг в 17-й цифре чётный.
    if exponent >= 0 {
        return;
    }
    // Точные цифры числа `mantissa / 2^k` — это цифры `mantissa * 5^k`.
    // У середины их на одну больше, чем в кратчайшей записи.
    let mut exact = mantissa;
    while exponent < 0 {
        exact = match exact.checked_mul(5) {
            Some(product) => product,
            None => return,
        };
        exponent += 1;
    }
    let text = exact.to_string();
    let count = digits.len();
    if count == 0 || text.len() != count + 1 {
        return;
    }
    let mut even: Vec<u8> = text.as_bytes()[..count].to_vec();
    if even[count - 1] == b'9' {
        return;
    }
    if even[count - 1] % 2 == 1 {
        even[count - 1] += 1;
    }
    // Под степенью двойки числа стоят вдвое чаще, и меньшая запись может читаться
    // уже соседним числом: так у 2^-24.
    let mut written = String::new();
    push_digits(&mut written, even.as_slice(), 0, count);
    written.push('e');
    written.push_str(
        (decimal_exponent as i64 - count as i64 + 1)
            .to_string()
            .as_str(),
    );
    if let Ok(back) = written.parse::<f64>() {
        if back == number {
            *digits = even;
        }
    }
}

/// Пишет `d.ddd * 10^exponent`: от 1e-5 до 1e16 — обычной дробью, иначе с порядком.
fn place_point(out: &mut String, digits: &[u8], exponent: i32) {
    if exponent < -5 || exponent > 15 {
        push_digits(out, digits, 0, 1);
        if digits.len() > 1 {
            out.push('.');
            push_digits(out, digits, 1, digits.len());
        }
        out.push('e');
        if exponent >= 0 {
            out.push('+');
        }
        out.push_str(exponent.to_string().as_str());
        return;
    }
    if exponent < 0 {
        out.push_str("0.");
        let mut zeros = -exponent - 1;
        while zeros > 0 {
            out.push('0');
            zeros -= 1;
        }
        push_digits(out, digits, 0, digits.len());
        return;
    }
    let whole = exponent as usize + 1;
    push_digits(out, digits, 0, whole);
    out.push('.');
    if digits.len() > whole {
        push_digits(out, digits, whole, digits.len());
    } else {
        out.push('0');
    }
}

/// Цифры `from..to`; недостающие справа — нули.
fn push_digits(out: &mut String, digits: &[u8], from: usize, to: usize) {
    let mut i = from;
    while i < to {
        let digit = if i < digits.len() { digits[i] } else { b'0' };
        out.push(digit as char);
        i += 1;
    }
}
