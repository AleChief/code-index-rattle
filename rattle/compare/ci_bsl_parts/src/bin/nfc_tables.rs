//! Печатает `nfc_tables.rs` по данным крейта, которым пользуется оригинал.
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::{canonical_combining_class, compose, decompose_canonical};
fn main() {
    let mut full: Vec<(u32, Vec<u32>)> = Vec::new();
    let mut pairs: Vec<(u32, u32, u32)> = Vec::new();
    let mut classes: Vec<(u32, u32, u8)> = Vec::new();
    for cp in 0..=0x10FFFFu32 {
        let Some(c) = char::from_u32(cp) else {
            continue;
        };
        let cc = canonical_combining_class(c);
        if cc != 0 {
            match classes.last_mut() {
                Some(l) if l.1 + 1 == cp && l.2 == cc => l.1 = cp,
                _ => classes.push((cp, cp, cc)),
            }
        }
        if (0xAC00..=0xD7A3).contains(&cp) {
            continue;
        }
        let mut d = Vec::new();
        decompose_canonical(c, |x| d.push(x));
        if d.len() == 1 && d[0] == c {
            continue;
        }
        full.push((cp, d.iter().map(|x| *x as u32).collect()));
        if d.len() > 1 {
            let head: String = d[..d.len() - 1].iter().collect::<String>().nfc().collect();
            let mut it = head.chars();
            if let (Some(a), None) = (it.next(), it.next()) {
                if compose(a, d[d.len() - 1]) == Some(c) {
                    pairs.push((a as u32, d[d.len() - 1] as u32, cp));
                }
            }
        }
    }
    pairs.sort();
    let max = full.iter().map(|x| x.1.len()).max().unwrap();
    eprintln!(
        "decomp {} max {} pairs {} classes {}",
        full.len(),
        max,
        pairs.len(),
        classes.len()
    );
    println!(
        "//! Таблицы канонической нормализации Unicode {:?}.",
        unicode_normalization::UNICODE_VERSION
    );
    println!(
        "//! Построены по данным крейта `unicode-normalization` 0.1.26, которым пользуется оригинал.\n"
    );
    println!("/// Символ и его полное каноническое разложение; ноль — нет символа.");
    println!(
        "pub static DECOMPOSED: [(u32, [u32; 4]); {}] = [",
        full.len()
    );
    for (cp, d) in &full {
        let g = |i: usize| d.get(i).copied().unwrap_or(0);
        println!(
            "    (0x{:X}, [0x{:X}, 0x{:X}, 0x{:X}, 0x{:X}]),",
            cp,
            g(0),
            g(1),
            g(2),
            g(3)
        );
    }
    println!("];\n\n/// Пара символов и символ, в который она складывается.");
    println!(
        "pub static COMPOSED: [(u32, u32, u32); {}] = [",
        pairs.len()
    );
    for (a, b, c) in &pairs {
        println!("    (0x{:X}, 0x{:X}, 0x{:X}),", a, b, c);
    }
    println!("];\n\n/// Первый и последний символ отрезка и их класс сочетания.");
    println!(
        "pub static CLASSES: [(u32, u32, u8); {}] = [",
        classes.len()
    );
    for (a, b, c) in &classes {
        println!("    (0x{:X}, 0x{:X}, {}),", a, b, c);
    }
    println!("];");
}
