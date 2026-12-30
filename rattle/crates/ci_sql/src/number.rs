//! Перевод чисел в текст и обратно теми же алгоритмами, что в SQLite 3.54
//! (`util.c`: `sqlite3AtoF`, `sqlite3Atoi64`, `sqlite3FpDecode`). Стандартный
//! разбор `f64` отличается: SQLite учитывает около 19 значащих цифр.

const BASE: [u64; 27] = [
    0x8000_0000_0000_0000,
    0xa000_0000_0000_0000,
    0xc800_0000_0000_0000,
    0xfa00_0000_0000_0000,
    0x9c40_0000_0000_0000,
    0xc350_0000_0000_0000,
    0xf424_0000_0000_0000,
    0x9896_8000_0000_0000,
    0xbebc_2000_0000_0000,
    0xee6b_2800_0000_0000,
    0x9502_f900_0000_0000,
    0xba43_b740_0000_0000,
    0xe8d4_a510_0000_0000,
    0x9184_e72a_0000_0000,
    0xb5e6_20f4_8000_0000,
    0xe35f_a931_a000_0000,
    0x8e1b_c9bf_0400_0000,
    0xb1a2_bc2e_c500_0000,
    0xde0b_6b3a_7640_0000,
    0x8ac7_2304_89e8_0000,
    0xad78_ebc5_ac62_0000,
    0xd8d7_26b7_177a_8000,
    0x8786_7832_6eac_9000,
    0xa968_163f_0a57_b400,
    0xd3c2_1bce_cced_a100,
    0x8459_5161_4014_84a0,
    0xa56f_a5b9_9019_a5c8,
];

const SCALE: [u64; 26] = [
    0x8049_a4ac_0c58_11ae,
    0xcf42_894a_5dce_35ea,
    0xa76c_5823_38ed_2621,
    0x873e_4f75_e222_4e68,
    0xda7f_5bf5_9096_6848,
    0xb080_392c_c434_9dec,
    0x8e93_8662_882a_f53e,
    0xe658_29b3_046b_0afa,
    0xba12_1a46_50e4_ddeb,
    0x964e_858c_91ba_2655,
    0xf2d5_6790_ab41_c2a2,
    0xc428_d05a_a475_1e4c,
    0x9e74_d1b7_91e0_7e48,
    0xcccc_cccc_cccc_cccc,
    0xcecb_8f27_f420_0f3a,
    0xa70c_3c40_a64e_6c51,
    0x86f0_ac99_b4e8_dafd,
    0xda01_ee64_1a70_8de9,
    0xb01a_e745_b101_e9e4,
    0x8e41_ade9_fbeb_c27d,
    0xe5d3_ef28_2a24_2e81,
    0xb9a7_4a06_37ce_2ee1,
    0x95f8_3d0a_1fb6_9cd9,
    0xf24a_01a7_3cf2_dccf,
    0xc3b8_3581_09e8_4f07,
    0x9e19_db92_b4e3_1ba9,
];

const SCALE_LO: [u32; 26] = [
    0x205b_896d,
    0x5206_4cad,
    0xaf2a_f2b8,
    0x5a77_44a7,
    0xaf39_a475,
    0xbd8d_794e,
    0x547e_b47b,
    0x0cb4_a5a3,
    0x92f3_4d62,
    0x3a6a_07f9,
    0xfae2_7299,
    0xaa97_e14c,
    0x775e_a265,
    0xcccc_cccc,
    0x0000_0000,
    0x9990_90b6,
    0x69a0_28bb,
    0xe80e_6f48,
    0x5ec0_5dd0,
    0x1458_8f14,
    0x8f16_68c9,
    0x6d95_3e2c,
    0x4abd_af10,
    0xbc63_3b39,
    0x0a86_2f81,
    0x6c07_a2c2,
];

/// Старшие 64 бита произведения и младшие 64 бита.
fn mul128(a: u64, b: u64) -> (u64, u64) {
    let r = (a as u128) * (b as u128);
    ((r >> 64) as u64, r as u64)
}

/// Старшие 96 бит произведения 96-битного `a:lo` на 64-битное `b`.
fn mul160(a: u64, lo: u32, b: u64) -> (u64, u32) {
    let r = (a as u128) * (b as u128) + (((lo as u128) * (b as u128)) >> 32);
    ((r >> 64) as u64, (r >> 32) as u32)
}

/// Старшие 96 бит степени десяти, `p` от -348 до 347.
fn power_of_ten(p: i32) -> (u64, u32) {
    if p == -1 {
        return (SCALE[13], SCALE_LO[13]);
    }
    if (0..27).contains(&p) {
        return (BASE[p as usize], 0);
    }
    let g = p.div_euclid(27);
    let n = p.rem_euclid(27) as usize;
    let at = (g + 13) as usize;
    if n == 0 {
        return (SCALE[at], SCALE_LO[at]);
    }
    let (mut x, mut lo) = mul160(SCALE[at], SCALE_LO[at], BASE[n]);
    if x >> 63 == 0 {
        x = (x << 1) | ((lo >> 31) as u64);
        lo = (lo << 1) | 1;
    }
    (x, lo)
}

fn pow10_to_2(p: i32) -> i32 {
    (p * 108853) >> 15
}

fn pow2_to_10(p: i32) -> i32 {
    (p * 78913) >> 18
}

/// `m * 2^e` -> `d * 10^p`, в `d` не меньше `n` значащих цифр.
fn binary_to_decimal(m: u64, e: i32, n: i32) -> (u64, i32) {
    let p = n - 1 - pow2_to_10(e + 63);
    let (h, _) = mul128(m, power_of_ten(p).0);
    let d = if n == 18 {
        let h = h >> (-(e + pow10_to_2(p) + 2));
        (h + ((h << 1) & 2)) >> 1
    } else {
        h >> (-(e + pow10_to_2(p) + 1))
    };
    (d, -p)
}

/// Ближайшее `f64` к `d * 10^p`; `d` не ноль.
fn decimal_to_binary(d: u64, p: i32) -> f64 {
    if p < -348 {
        return 0.0;
    }
    if p > 347 {
        return f64::INFINITY;
    }
    let b = 64 - d.leading_zeros() as i32;
    let lp = pow10_to_2(p);
    let mut e = 53 - b - lp;
    if e > 1074 {
        if e >= 1130 {
            return 0.0;
        }
        e = 1074;
    }
    let s = -(e - (64 - b) + lp + 3);
    let (mut high, mut low) = power_of_ten(p);
    if low != 0 {
        high = high.wrapping_add(1);
        low = !low;
    }
    let x = d << (64 - b);
    let (mut hi, lo) = mul128(x, high);
    let mid1 = (lo >> 32) as u32;
    let mut sticky = 1u64;
    if hi & ((1u64 << s) - 1) == 0 {
        let mid2 = (mul128(x, (low as u64) << 32).0 >> 32) as u32;
        sticky = (mid1.wrapping_sub(mid2) > 1) as u64;
        if mid1 < mid2 {
            hi = hi.wrapping_sub(1);
        }
    }
    let mut u = (hi >> s) | sticky;
    if u >= (1u64 << 55) - 2 {
        u = (u >> 1) | (u & 1);
        e -= 1;
    }
    let mut m = (u + 1 + ((u >> 2) & 1)) >> 2;
    if e <= -972 {
        return f64::INFINITY;
    }
    if m & (1u64 << 52) != 0 {
        m = (m & !(1u64 << 52)) | (((1075 - e) as u64) << 52);
    }
    f64::from_bits(m)
}

/// Пробельные символы SQLite: пробел и `\t \n \v \f \r`.
pub fn is_space(b: u8) -> bool {
    b == b' ' || (9..=13).contains(&b)
}

/// Итог разбора вещественного числа.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Parsed {
    pub value: f64,
    /// В начале есть хоть какое-то число.
    pub prefix: bool,
    /// Число занимает весь текст (пробелы по краям не в счёт).
    pub whole: bool,
    /// Есть десятичная точка или порядок.
    pub real: bool,
    /// Значащих цифр больше девятнадцати.
    pub long: bool,
}

const MANTISSA_LIMIT: u64 = (u64::MAX - 9) / 10;

fn digit(text: &[u8], at: usize) -> Option<u64> {
    match text.get(at) {
        Some(b) if b.is_ascii_digit() => Some((b - b'0') as u64),
        _ => None,
    }
}

/// Разбор как в `sqlite3AtoF`. Текст кончается на первом NUL.
pub fn parse_real(text: &[u8]) -> Parsed {
    let none = Parsed {
        value: 0.0,
        prefix: false,
        whole: false,
        real: false,
        long: false,
    };
    let mut at = 0;
    while at < text.len() && is_space(text[at]) {
        at += 1;
    }
    let mut negative = false;
    match text.get(at) {
        Some(b'-') => {
            negative = true;
            at += 1;
        }
        Some(b'+') => at += 1,
        _ => {}
    }
    let mut s = 0u64;
    let mut d = 0i32;
    let mut seen = false;
    let mut real = false;
    let mut long = false;
    while let Some(v) = digit(text, at) {
        seen = true;
        s = s * 10 + v;
        at += 1;
        if s >= MANTISSA_LIMIT {
            long = true;
            while digit(text, at).is_some() {
                at += 1;
                d = d.saturating_add(1);
            }
            break;
        }
    }
    if text.get(at) == Some(&b'.') {
        at += 1;
        while let Some(v) = digit(text, at) {
            seen = true;
            if s < MANTISSA_LIMIT {
                s = s * 10 + v;
                d = d.saturating_sub(1);
            } else {
                long = true;
            }
            at += 1;
        }
        if !seen {
            return none;
        }
        real = true;
    } else if !seen {
        return none;
    }
    if matches!(text.get(at), Some(b'e') | Some(b'E')) {
        let mut next = at + 1;
        let mut minus = false;
        match text.get(next) {
            Some(b'-') => {
                minus = true;
                next += 1;
            }
            Some(b'+') => next += 1,
            _ => {}
        }
        if digit(text, next).is_some() {
            let mut exp = 0i32;
            while let Some(v) = digit(text, next) {
                exp = if exp < 10000 {
                    exp * 10 + v as i32
                } else {
                    10000
                };
                next += 1;
            }
            real = true;
            d = if minus {
                d.saturating_sub(exp)
            } else {
                d.saturating_add(exp)
            };
            at = next;
        }
    }
    let mut value = if s == 0 { 0.0 } else { decimal_to_binary(s, d) };
    if negative {
        value = -value;
    }
    while at < text.len() && is_space(text[at]) {
        at += 1;
    }
    let whole = at >= text.len() || text[at] == 0;
    Parsed {
        value,
        prefix: true,
        whole,
        real,
        long,
    }
}

/// Чем кончился разбор целого.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntParse {
    /// Весь текст — целое, которое помещается в `i64`.
    Exact,
    /// После целого есть лишний текст.
    Extra,
    /// Не помещается в `i64` (значение прижато к краю).
    Overflow,
    /// Ровно 9223372036854775808 без минуса.
    Border,
    /// Целого в начале нет.
    None,
}

/// Разбор как в `sqlite3Atoi64`.
pub fn parse_int(text: &[u8]) -> (i64, IntParse) {
    let mut at = 0;
    while at < text.len() && is_space(text[at]) {
        at += 1;
    }
    let mut negative = false;
    match text.get(at) {
        Some(b'-') => {
            negative = true;
            at += 1;
        }
        Some(b'+') => at += 1,
        _ => {}
    }
    let start = at;
    while text.get(at) == Some(&b'0') {
        at += 1;
    }
    let digits = at;
    let mut u = 0u128;
    while let Some(v) = digit(text, at) {
        if at - digits < 25 {
            u = u * 10 + v as u128;
        }
        at += 1;
    }
    let mut state = IntParse::Exact;
    if at == start {
        state = IntParse::None;
    } else {
        let mut rest = at;
        while rest < text.len() {
            if !is_space(text[rest]) {
                state = IntParse::Extra;
                break;
            }
            rest += 1;
        }
    }
    let border = 1u128 << 63;
    if u < border {
        let value = u as i64;
        return (if negative { -value } else { value }, state);
    }
    let edge = if negative { i64::MIN } else { i64::MAX };
    if u > border {
        return (edge, IntParse::Overflow);
    }
    (edge, if negative { state } else { IntParse::Border })
}

fn hex_digit(b: u8) -> Option<u64> {
    match b {
        b'0'..=b'9' => Some((b - b'0') as u64),
        b'a'..=b'f' => Some((b - b'a' + 10) as u64),
        b'A'..=b'F' => Some((b - b'A' + 10) as u64),
        _ => None,
    }
}

/// Литерал `0x…`: до 16 значащих цифр, иначе `None`.
pub fn parse_hex(digits: &[u8]) -> Option<i64> {
    let mut u = 0u64;
    let mut count = 0;
    for &b in digits {
        let v = hex_digit(b)?;
        if u != 0 || v != 0 {
            count += 1;
        }
        if count > 16 {
            return None;
        }
        u = (u << 4) | v;
    }
    Some(u as i64)
}

/// Десятичная запись: цифры и место точки (`0.digits * 10^point`).
#[derive(Debug, Clone, PartialEq)]
pub struct Decimal {
    pub negative: bool,
    /// 0 — обычное число, 1 — бесконечность, 2 — NaN.
    pub special: u8,
    /// Цифры `'0'..='9'`, хвостовых нулей нет.
    pub digits: Vec<u8>,
    pub point: i32,
}

/// Округлить `z[..n]` по цифре `z[round]`; `true` — появилась новая старшая цифра.
fn round_digits(z: &mut Vec<u8>, round: usize) -> bool {
    let up = z.get(round).is_some_and(|b| *b >= b'5');
    z.truncate(round);
    if !up {
        return false;
    }
    let mut j = round;
    while j > 0 {
        j -= 1;
        if z[j] < b'9' {
            z[j] += 1;
            return false;
        }
        z[j] = b'0';
    }
    z.insert(0, b'1');
    true
}

fn digits_value(z: &[u8], count: usize) -> u64 {
    let mut v = 0u64;
    for b in &z[..count] {
        v = v * 10 + (b - b'0') as u64;
    }
    v
}

/// При точности 17 попробовать запись короче, если она читается в то же число.
fn shorten(z: &[u8], r: f64, exp: i32, point: i32) -> usize {
    let n = z.len() as i32;
    if z[15] == b'9' && z[14] == b'9' {
        let mut jj = 14;
        while jj > 0 && z[jj - 1] == b'9' {
            jj -= 1;
        }
        let v = if jj == 0 { 1 } else { digits_value(z, jj) + 1 };
        if r == decimal_to_binary(v, exp + n - jj as i32) {
            return jj + 1;
        }
    } else if point >= n || (z[15] == b'0' && z[14] == b'0' && z[13] == b'0') {
        let mut jj = 13;
        while jj > 1 && z[jj - 1] == b'0' {
            jj -= 1;
        }
        if r == decimal_to_binary(digits_value(z, jj), exp + n - jj as i32) {
            return jj + 1;
        }
    }
    17
}

/// Как `sqlite3FpDecode`: `round > 0` — столько значащих цифр, `round <= 0` —
/// столько цифр после точки; всего не больше `max` цифр.
pub fn decode_real(value: f64, round: i32, max: usize) -> Decimal {
    let negative = value < 0.0;
    let r = if negative { -value } else { value };
    if r == 0.0 {
        return Decimal {
            negative: false,
            special: 0,
            digits: vec![b'0'],
            point: 1,
        };
    }
    let bits = r.to_bits();
    let e = ((bits >> 52) & 0x7ff) as i32;
    if e == 0x7ff {
        let special = if r.is_nan() { 2 } else { 1 };
        return Decimal {
            negative,
            special,
            digits: Vec::new(),
            point: 0,
        };
    }
    let mut v = bits & 0x000f_ffff_ffff_ffff;
    let e = if e == 0 {
        let shift = v.leading_zeros() as i32;
        v <<= shift;
        -1074 - shift
    } else {
        v = (v << 11) | (1u64 << 63);
        e - 1086
    };
    let want = if round <= 0 || round >= 18 {
        18
    } else {
        round + 1
    };
    let (d, exp) = binary_to_decimal(v, e, want);
    let mut z = d.to_string().into_bytes();
    let mut point = z.len() as i32 + exp;
    let mut round = round;
    if round <= 0 {
        round = point.saturating_sub(round);
        if round == 0 && z[0] >= b'5' {
            round = 1;
            z.insert(0, b'0');
            point += 1;
        }
    }
    if round > 0 && ((round as usize) < z.len() || z.len() > max) {
        let mut keep = (round as usize).min(max);
        if keep == 17 && z.len() >= 17 {
            keep = shorten(&z, r, exp, point);
        }
        if round_digits(&mut z, keep) {
            point += 1;
        }
    }
    while z.len() > 1 && z[z.len() - 1] == b'0' {
        z.pop();
    }
    Decimal {
        negative,
        special: 0,
        digits: z,
        point,
    }
}

/// Текст вещественного числа: `%!.17g` в SQLite.
pub fn real_to_text(value: f64) -> String {
    let d = decode_real(value, 17, 20);
    if d.special == 2 {
        return "NaN".to_string();
    }
    if d.special == 1 {
        return if d.negative {
            "-Inf".to_string()
        } else {
            "Inf".to_string()
        };
    }
    let mut out = String::new();
    if d.negative {
        out.push('-');
    }
    let exp = d.point - 1;
    let n = d.digits.len() as i32;
    let at = |i: i32| -> char {
        match d.digits.get(i as usize) {
            Some(b) if i >= 0 => *b as char,
            _ => '0',
        }
    };
    if !(-4..=16).contains(&exp) {
        out.push(at(0));
        out.push('.');
        if n <= 1 {
            out.push('0');
        }
        for i in 1..n {
            out.push(at(i));
        }
        out.push('e');
        out.push(if exp < 0 { '-' } else { '+' });
        let e = exp.unsigned_abs();
        if e < 10 {
            out.push('0');
        }
        out.push_str(e.to_string().as_str());
        return out;
    }
    if exp < 0 {
        out.push_str("0.");
        for _ in 0..(-exp - 1) {
            out.push('0');
        }
        for i in 0..n {
            out.push(at(i));
        }
        return out;
    }
    for i in 0..=exp {
        out.push(at(i));
    }
    out.push('.');
    if n <= exp + 1 {
        out.push('0');
    }
    for i in (exp + 1)..n {
        out.push(at(i));
    }
    out
}

/// Целое из вещественного: отбросить дробь, прижать к краям `i64`.
pub fn real_to_int(r: f64) -> i64 {
    r as i64
}
