//! Печатает конец `crates/ci_words/src/tables.rs`: таблицы нормализации из того же крейта, что берёт оригинал.
//!
//!     cargo run --release --bin nfc
use std::collections::HashMap;
use unicode_normalization::char::{canonical_combining_class, compose, decompose_canonical};

fn emit(kind: &str, name: &str, doc: &str, rows: &[(u32, u32, u32)]) {
    println!("\n/// {doc}\npub {kind} {name}: [(u32, u32, u32); {}] = [", rows.len());
    for (a, b, c) in rows {
        println!("    ({a}, {b}, {c}),");
    }
    println!("];");
}

fn full(c: char) -> Vec<char> {
    let mut out = Vec::new();
    decompose_canonical(c, |part| out.push(part));
    out
}

fn main() {
    let chars = || (0..0x110000u32).filter(|c| !(0xAC00..0xAC00 + 11172).contains(c)).filter_map(char::from_u32);
    // Символы по их полному разложению: первая часть разложения сама бывает составной.
    let mut whole: HashMap<Vec<char>, Vec<char>> = HashMap::new();
    let (mut parts, mut pairs) = (Vec::new(), Vec::new());
    for c in chars() {
        let codes = full(c);
        if codes != [c] {
            whole.entry(codes).or_default().push(c);
        }
    }
    for c in chars() {
        let codes = full(c);
        if codes == [c] {
            continue;
        }
        let last = codes[codes.len() - 1];
        let start = &codes[..codes.len() - 1];
        let mut heads = whole.get(start).cloned().unwrap_or_default();
        if let [one] = start {
            heads.insert(0, *one);
        }
        // Собирается обратно - значит, первая часть известна; иначе годится любая с тем же разложением.
        let head = heads.iter().find(|head| compose(**head, last) == Some(c)).or(heads.first());
        match (codes.len(), head) {
            (1, _) => parts.push((c as u32, last as u32, 0)),
            (_, Some(head)) => {
                parts.push((c as u32, *head as u32, last as u32));
                if compose(*head, last) == Some(c) {
                    pairs.push((*head as u32, last as u32, c as u32));
                }
            }
            (_, None) => panic!("{c:?}: разложение {codes:?} не из двух частей"),
        }
    }
    pairs.sort();
    let mut classes: Vec<(u32, u32, u32)> = Vec::new();
    for c in chars() {
        let (code, class) = (c as u32, canonical_combining_class(c) as u32);
        match classes.last_mut() {
            _ if class == 0 => {}
            Some(last) if last.1 + 1 == code && last.2 == class => last.1 = code,
            _ => classes.push((code, code, class)),
        }
    }
    emit("static", "DECOMPOSITIONS", "Каноническое разложение: символ, первая часть, вторая часть (0 — одна часть).", &parts);
    emit("const", "COMPOSITIONS", "Каноническая сборка: первая часть, вторая часть, символ.", &pairs);
    emit("const", "COMBINING", "Классы сочетаемости: начало, конец, класс.", &classes);
}
