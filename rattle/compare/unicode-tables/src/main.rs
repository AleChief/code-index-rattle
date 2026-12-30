use regex_syntax::hir::{Class, ClassUnicode, ClassUnicodeRange, HirKind};
fn cls(p: &str) -> Vec<(u32, u32)> {
    let h = regex_syntax::parse(p).unwrap();
    match h.kind() {
        HirKind::Class(Class::Unicode(c)) => c.iter().map(|r| (r.start() as u32, r.end() as u32)).collect(),
        HirKind::Literal(l) => { let s = std::str::from_utf8(&l.0).unwrap(); let c = s.chars().next().unwrap() as u32; vec![(c, c)] }
        k => panic!("{p} {k:?}"),
    }
}
fn emit(name: &str, doc: &str, v: &[u32]) {
    println!("\n/// {doc}\npub const {name}: &[u32; {}] = &[", v.len());
    let mut line = String::from("   ");
    for x in v {
        let t = format!(" 0x{x:x},");
        if line.len() + t.len() > 100 { println!("{line}"); line = String::from("   "); }
        line.push_str(&t);
    }
    println!("{line}\n];");
}
fn flat(v: &[(u32, u32)]) -> Vec<u32> { v.iter().flat_map(|&(a, b)| [a, b]).collect() }
fn main() {
    println!("//! Данные Unicode 16.0.0: сгенерировано из таблиц крейта regex-syntax 0.8.11,");
    println!("//! чтобы классы совпадали с оригиналом до символа. Руками не править.");
    println!("//! Исходные данные — Unicode Character Database, лицензия Unicode-3.0.");
    let word = cls(r"\w");
    emit("WORD", "`\\w`: пары «первый код, последний код».", &flat(&word));
    emit("SPACE", "`\\s`, он же White_Space.", &flat(&cls(r"\s")));
    let cats = ["Lu","Ll","Lt","Lm","Lo","Mn","Mc","Me","Nd","Nl","No","Pc","Pd","Ps","Pe","Pi","Pf","Po","Sm","Sc","Sk","So","Zs","Zl","Zp","Cc","Cf","Co","Cn"];
    // категории — разбиение всех кодов; суррогаты (Cs) получают номер 29
    let mut all: Vec<(u32, u32, u32)> = vec![(0xD800, 0xDFFF, 29)];
    for (i, c) in cats.iter().enumerate() {
        for (a, b) in cls(&format!("\\p{{{c}}}")) {
            // диапазоны char перескакивают через суррогаты
            if a < 0xD800 && b > 0xDFFF { all.push((a, 0xD7FF, i as u32)); all.push((0xE000, b, i as u32)); }
            else { all.push((a, b, i as u32)); }
        }
    }
    all.sort();
    let mut next = 0; let mut v = vec![];
    for &(a, b, c) in &all { assert_eq!(a, next, "дыра в разбиении"); next = b + 1; v.push(a * 32 + c); }
    assert_eq!(next, 0x110000);
    emit("CATEGORIES", "Разбиение кодов по категориям: `первый код * 32 + номер категории`; до начала следующей.", &v);
    for (name, s) in [("CYRILLIC","Cyrillic"),("LATIN","Latin"),("GREEK","Greek"),("HAN","Han"),("ARABIC","Arabic"),("HEBREW","Hebrew"),("ARMENIAN","Armenian"),("GEORGIAN","Georgian")] {
        emit(name, &format!("Письменность {s}."), &flat(&cls(&format!("\\p{{Script={s}}}"))));
    }
    let mut f = vec![];
    for c in 0..0x110000u32 {
        let Some(c) = char::from_u32(c) else { continue };
        let mut k = ClassUnicode::new([ClassUnicodeRange::new(c, c)]);
        k.case_fold_simple();
        for r in k.iter() { for d in r.start()..=r.end() { if d != c { f.push(c as u32); f.push(d as u32); } } }
    }
    emit("FOLD", "Простая свёртка регистра: пары «код, равный ему без учёта регистра код», по возрастанию.", &f);
    eprintln!("word {} cats {} fold {}", word.len(), v.len(), f.len());
    // порог размера
    let m = regex_syntax::is_word_character('я'); let _ = m;
}
