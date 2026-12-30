//! Сверка nfc.rs с unicode-normalization: все кодовые точки, пары и случайные строки.
use ci_bsl_parts::nfc::nfc;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::canonical_combining_class;

fn check(text: &str, bad: &mut u64) {
    let want: String = text.nfc().collect();
    if nfc(text) != want {
        *bad += 1;
        if *bad < 20 {
            println!(
                "{:?} -> {:?}, надо {:?}",
                text.escape_unicode().to_string(),
                nfc(text).escape_unicode().to_string(),
                want.escape_unicode().to_string()
            );
        }
    }
}

fn main() {
    let (mut bad, mut count) = (0u64, 0u64);
    let all: Vec<char> = (0..=0x10FFFFu32).filter_map(char::from_u32).collect();
    let mut active: Vec<char> = Vec::new();
    for &c in &all {
        let s = c.to_string();
        let nfd: String = s.nfd().collect();
        for t in [
            s.clone(),
            nfd.clone(),
            format!("a{s}\u{301}"),
            format!("{s}\u{306}\u{323}"),
        ] {
            check(&t, &mut bad);
            count += 1;
        }
        if nfd != s || canonical_combining_class(c) != 0 {
            for d in nfd.chars() {
                active.push(d);
            }
            active.push(c);
        }
    }
    active.sort();
    active.dedup();
    for r in [
        0x1100u32..0x1113,
        0x1161..0x1176,
        0x11A7..0x11C3,
        0xAC00..0xAC40,
        0x410..0x460,
    ] {
        active.extend(r.filter_map(char::from_u32));
    }
    println!(
        "одиночные: {count}, расхождений {bad}, активных знаков {}",
        active.len()
    );
    let mut x: u64 = 0x9E3779B97F4A7C15;
    for _ in 0..5_000_000u64 {
        let mut t = String::new();
        let mut next = || {
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            (x.wrapping_mul(0x2545F4914F6CDD1D) >> 16) as usize
        };
        let len = next() % 7 + 1;
        for _ in 0..len {
            t.push(active[next() % active.len()]);
        }
        check(&t, &mut bad);
        count += 1;
    }
    println!("всего: {count}, расхождений {bad}");
}
