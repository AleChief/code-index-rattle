//! Значение ячейки и правила типов SQLite: сродство, приведение, сравнение.

use crate::number::{IntParse, parse_int, parse_real, real_to_int, real_to_text};
use std::cmp::Ordering;
use std::rc::Rc;

/// `Text` взят из индекса без копирования, `Str` вычислен запросом, `Json` —
/// текст с признаком JSON (subtype), который видят другие функции `json_*`.
#[derive(Debug, Clone)]
pub enum Value<'a> {
    Null,
    Int(i64),
    Real(f64),
    Text(&'a str),
    Str(Rc<String>),
    Json(Rc<String>),
    Blob(Rc<Vec<u8>>),
}

/// Сродство. Порядок вариантов — как у кодов SQLite.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Affinity {
    #[default]
    None,
    Blob,
    Text,
    Numeric,
    Integer,
    Real,
    FlexNum,
}

/// Порядок сравнения текста.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Collation {
    #[default]
    Binary,
    NoCase,
    RTrim,
}

impl Affinity {
    pub fn is_numeric(self) -> bool {
        self >= Affinity::Numeric
    }

    /// Сродство по имени типа из объявления колонки или `CAST`.
    pub fn of_type(name: &str) -> Affinity {
        let upper = name.to_ascii_uppercase();
        let text = upper.as_str();
        if text.contains("INT") {
            return Affinity::Integer;
        }
        if text.contains("CHAR") || text.contains("CLOB") || text.contains("TEXT") {
            return Affinity::Text;
        }
        if text.contains("BLOB") {
            return Affinity::Blob;
        }
        if text.contains("REAL") || text.contains("FLOA") || text.contains("DOUB") {
            return Affinity::Real;
        }
        Affinity::Numeric
    }
}

impl Collation {
    pub fn by_name(name: &str) -> Option<Collation> {
        if name.eq_ignore_ascii_case("BINARY") {
            Some(Collation::Binary)
        } else if name.eq_ignore_ascii_case("NOCASE") {
            Some(Collation::NoCase)
        } else if name.eq_ignore_ascii_case("RTRIM") {
            Some(Collation::RTrim)
        } else {
            None
        }
    }
}

pub fn text_value<'a>(text: String) -> Value<'a> {
    Value::Str(Rc::new(text))
}

pub fn json_value<'a>(text: String) -> Value<'a> {
    Value::Json(Rc::new(text))
}

/// То же значение без признака JSON.
pub fn plain<'a>(value: Value<'a>) -> Value<'a> {
    match value {
        Value::Json(text) => Value::Str(text),
        value => value,
    }
}

pub fn blob_value<'a>(bytes: Vec<u8>) -> Value<'a> {
    Value::Blob(Rc::new(bytes))
}

pub fn bool_value<'a>(v: bool) -> Value<'a> {
    Value::Int(if v { 1 } else { 0 })
}

/// NaN в SQLite — это NULL.
pub fn real_value<'a>(r: f64) -> Value<'a> {
    if r.is_nan() {
        Value::Null
    } else {
        Value::Real(r)
    }
}

/// Байты текста или blob.
fn raw<'v>(v: &'v Value<'_>) -> Option<&'v [u8]> {
    match v {
        Value::Text(s) => Some(s.as_bytes()),
        Value::Str(s) | Value::Json(s) => Some(s.as_bytes()),
        Value::Blob(b) => Some(b.as_slice()),
        _ => None,
    }
}

impl<'a> Value<'a> {
    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }

    pub fn is_text(&self) -> bool {
        matches!(self, Value::Text(_) | Value::Str(_) | Value::Json(_))
    }

    /// Текст без копирования; у чисел, NULL и blob его нет.
    pub fn text(&self) -> Option<&str> {
        match self {
            Value::Text(s) => Some(s),
            Value::Str(s) | Value::Json(s) => Some(s.as_str()),
            _ => None,
        }
    }

    /// Текстовый вид, как `sqlite3_value_text`; NULL остаётся NULL.
    pub fn to_text(&self) -> Value<'a> {
        match self {
            Value::Int(i) => text_value(i.to_string()),
            Value::Real(r) => text_value(real_to_text(*r)),
            Value::Blob(b) => text_value(String::from_utf8_lossy(b.as_slice()).to_string()),
            other => other.clone(),
        }
    }

    /// Текст копией; у NULL он пуст.
    pub fn to_owned_text(&self) -> String {
        match self.to_text().text() {
            Some(text) => text.to_string(),
            None => String::new(),
        }
    }

    pub fn as_int(&self) -> i64 {
        match self {
            Value::Null => 0,
            Value::Int(i) => *i,
            Value::Real(r) => real_to_int(*r),
            other => match raw(other) {
                Some(bytes) => parse_int(bytes).0,
                None => 0,
            },
        }
    }

    pub fn as_real(&self) -> f64 {
        match self {
            Value::Null => 0.0,
            Value::Int(i) => *i as f64,
            Value::Real(r) => *r,
            other => match raw(other) {
                Some(bytes) => parse_real(bytes).value,
                None => 0.0,
            },
        }
    }

    /// Истина, ложь или NULL (`None`).
    pub fn truth(&self) -> Option<bool> {
        match self {
            Value::Null => None,
            Value::Int(i) => Some(*i != 0),
            other => Some(other.as_real() != 0.0),
        }
    }

    /// Число для арифметики (`numericType`): целое, вещественное или NULL.
    pub fn to_number(&self) -> Value<'a> {
        let bytes = match raw(self) {
            Some(bytes) => bytes,
            None => return self.clone(),
        };
        let real = parse_real(bytes);
        if !real.real {
            let (value, state) = parse_int(bytes);
            let fits = if real.prefix && real.whole {
                state == IntParse::Exact
            } else {
                matches!(state, IntParse::Exact | IntParse::Extra | IntParse::None)
            };
            if fits {
                return Value::Int(value);
            }
        }
        Value::Real(real.value)
    }

    /// Текст, похожий на число, становится числом (`applyNumericAffinity`).
    fn numeric_text(self, try_int: bool) -> Value<'a> {
        let bytes = match self.text() {
            Some(text) => text.as_bytes(),
            None => return self,
        };
        // Быстрый отказ: число начинается с цифры, знака, точки или пробела.
        match bytes.first() {
            Some(b) if b.is_ascii_digit() || b"+-. \t\n\r\x0b\x0c".contains(b) => {}
            _ => return self,
        }
        let real = parse_real(bytes);
        if !real.prefix || !real.whole {
            return self;
        }
        if !real.real {
            let near = real_to_int(real.value);
            if same_as_int(real.value, near) {
                return Value::Int(near);
            }
            let (value, state) = parse_int(bytes);
            if state == IntParse::Exact {
                return Value::Int(value);
            }
        }
        if try_int {
            integer_affinity(real.value)
        } else {
            Value::Real(real.value)
        }
    }

    /// Применить сродство без потерь (`applyAffinity`).
    pub fn apply(self, affinity: Affinity) -> Value<'a> {
        match affinity {
            Affinity::None | Affinity::Blob => self,
            Affinity::Text => match self {
                Value::Int(_) | Value::Real(_) => self.to_text(),
                other => other,
            },
            _ => match self {
                Value::Real(r) if affinity != Affinity::FlexNum => integer_affinity(r),
                Value::Text(_) | Value::Str(_) | Value::Json(_) => self.numeric_text(true),
                other => other,
            },
        }
    }

    /// Аргумент функции, похожий на число (`sqlite3_value_numeric_type`).
    pub fn numeric_argument(self) -> Value<'a> {
        self.numeric_text(false)
    }

    /// `CAST(x AS тип)`.
    pub fn cast(self, affinity: Affinity) -> Value<'a> {
        if self.is_null() {
            return Value::Null;
        }
        match affinity {
            Affinity::None | Affinity::Blob => match self {
                Value::Blob(b) => Value::Blob(b),
                other => blob_value(other.to_owned_text().into_bytes()),
            },
            Affinity::Text => self.to_text(),
            Affinity::Integer => Value::Int(self.as_int()),
            Affinity::Real => Value::Real(self.as_real()),
            Affinity::Numeric | Affinity::FlexNum => {
                let bytes = match raw(&self) {
                    Some(bytes) => bytes,
                    None => return self,
                };
                let real = parse_real(bytes);
                if !real.real {
                    let (value, state) = parse_int(bytes);
                    if !matches!(state, IntParse::Overflow | IntParse::Border) {
                        return Value::Int(value);
                    }
                }
                let near = real_to_int(real.value);
                if same_as_int(real.value, near) {
                    Value::Int(near)
                } else {
                    Value::Real(real.value)
                }
            }
        }
    }
}

/// `sqlite3VdbeIntegerAffinity`: вещественное без дроби становится целым.
fn integer_affinity<'a>(r: f64) -> Value<'a> {
    let i = real_to_int(r);
    if r == i as f64 && i > i64::MIN && i < i64::MAX {
        Value::Int(i)
    } else {
        Value::Real(r)
    }
}

/// `sqlite3RealSameAsInt`.
fn same_as_int(r: f64, i: i64) -> bool {
    r == 0.0
        || (r.to_bits() == (i as f64).to_bits()
            && (-2251799813685248..2251799813685248).contains(&i))
}

/// Сравнение целого с вещественным без потери точности.
fn compare_int_real(i: i64, r: f64) -> Ordering {
    if r < -9223372036854775808.0 {
        return Ordering::Greater;
    }
    if r >= 9223372036854775808.0 {
        return Ordering::Less;
    }
    let whole = r as i64;
    if i != whole {
        return i.cmp(&whole);
    }
    let back = whole as f64;
    if back < r {
        Ordering::Less
    } else if back > r {
        Ordering::Greater
    } else {
        Ordering::Equal
    }
}

fn compare_reals(a: f64, b: f64) -> Ordering {
    if a < b {
        Ordering::Less
    } else if a > b {
        Ordering::Greater
    } else {
        Ordering::Equal
    }
}

fn trim_spaces(bytes: &[u8]) -> &[u8] {
    let mut end = bytes.len();
    while end > 0 && bytes[end - 1] == b' ' {
        end -= 1;
    }
    &bytes[..end]
}

fn compare_nocase(a: &[u8], b: &[u8]) -> Ordering {
    let common = a.len().min(b.len());
    let mut i = 0;
    while i < common {
        let x = a[i].to_ascii_lowercase();
        let y = b[i].to_ascii_lowercase();
        if x != y {
            return x.cmp(&y);
        }
        i += 1;
    }
    a.len().cmp(&b.len())
}

pub fn compare_text(a: &str, b: &str, collation: Collation) -> Ordering {
    match collation {
        Collation::Binary => a.as_bytes().cmp(b.as_bytes()),
        Collation::NoCase => compare_nocase(a.as_bytes(), b.as_bytes()),
        Collation::RTrim => trim_spaces(a.as_bytes()).cmp(trim_spaces(b.as_bytes())),
    }
}

fn class(v: &Value) -> u8 {
    match v {
        Value::Null => 0,
        Value::Int(_) | Value::Real(_) => 1,
        Value::Blob(_) => 3,
        _ => 2,
    }
}

/// Порядок сортировки: NULL, числа, текст, blob.
pub fn compare(a: &Value, b: &Value, collation: Collation) -> Ordering {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => return x.cmp(y),
        (Value::Real(x), Value::Real(y)) => return compare_reals(*x, *y),
        (Value::Int(x), Value::Real(y)) => return compare_int_real(*x, *y),
        (Value::Real(x), Value::Int(y)) => return compare_int_real(*y, *x).reverse(),
        (Value::Blob(x), Value::Blob(y)) => return x.as_slice().cmp(y.as_slice()),
        _ => {}
    }
    match (a.text(), b.text()) {
        (Some(x), Some(y)) => compare_text(x, y, collation),
        _ => class(a).cmp(&class(b)),
    }
}

pub fn same(a: &Value, b: &Value, collation: Collation) -> bool {
    compare(a, b, collation) == Ordering::Equal
}

/// Привести операнды сравнения к сродству `affinity`.
fn compare_as(a: &Value, b: &Value, affinity: Affinity, collation: Collation) -> Ordering {
    if affinity.is_numeric() && (a.is_text() || b.is_text()) {
        let x = a.clone().numeric_text(false);
        let y = b.clone().numeric_text(false);
        return compare(&x, &y, collation);
    }
    if affinity == Affinity::Text && (a.is_text() || b.is_text()) {
        let x = a.clone().apply(Affinity::Text);
        let y = b.clone().apply(Affinity::Text);
        return compare(&x, &y, collation);
    }
    compare(a, b, collation)
}

/// Сравнение оператором; `None` — один из операндов NULL.
pub fn compare_values(
    a: &Value,
    b: &Value,
    affinity: Affinity,
    collation: Collation,
) -> Option<Ordering> {
    if let (Value::Int(x), Value::Int(y)) = (a, b) {
        return Some(x.cmp(y));
    }
    if a.is_null() || b.is_null() {
        return None;
    }
    Some(compare_as(a, b, affinity, collation))
}

const HASH_SEED: u64 = 0x9e37_79b9_7f4a_7c15;

fn mix(h: u64, v: u64) -> u64 {
    let x = (h ^ v).wrapping_mul(0xff51_afd7_ed55_8ccd);
    x ^ (x >> 32)
}

fn hash_bytes(bytes: &[u8], fold: bool, mut h: u64) -> u64 {
    let mut at = 0;
    while at + 8 <= bytes.len() {
        let mut word = 0u64;
        for b in &bytes[at..at + 8] {
            let b = if fold { b.to_ascii_lowercase() } else { *b };
            word = (word << 8) | b as u64;
        }
        h = mix(h, word);
        at += 8;
    }
    let mut word = 1u64;
    for b in &bytes[at..] {
        let b = if fold { b.to_ascii_lowercase() } else { *b };
        word = (word << 8) | b as u64;
    }
    mix(mix(h, word), bytes.len() as u64)
}

/// Хеш, согласованный с `same`: 1 и 1.0 дают одно и то же.
pub fn hash_value(v: &Value, collation: Collation, h: u64) -> u64 {
    let h = h ^ HASH_SEED;
    match v {
        Value::Null => mix(h, 7),
        Value::Int(i) => mix(h, *i as u64),
        Value::Real(r) => match integer_affinity(*r) {
            Value::Int(i) => mix(h, i as u64),
            _ => mix(h, (*r as i64) as u64),
        },
        Value::Blob(b) => hash_bytes(b.as_slice(), false, mix(h, 3)),
        other => {
            let bytes = match other.text() {
                Some(text) => text.as_bytes(),
                None => return h,
            };
            match collation {
                Collation::Binary => hash_bytes(bytes, false, h),
                Collation::NoCase => hash_bytes(bytes, true, h),
                Collation::RTrim => hash_bytes(trim_spaces(bytes), false, h),
            }
        }
    }
}
