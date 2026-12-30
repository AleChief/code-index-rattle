use std::time::Instant;
fn main() {
    let pats = [r"\w".repeat(20000), format!("[{}]", r"\W\pL".repeat(20000)), "(a{1000}){1000}".into(), "a?".repeat(3000), format!("({})*b", "a?".repeat(300)), "(".repeat(1_000_000), "[[:alpha:]&&\\w]".repeat(3000), format!("(?i){}", "[а-яё]".repeat(5000)), (0..3000).map(|i| format!("слово{i}")).collect::<Vec<_>>().join("|"), format!("[{}]", (0..5000u32).map(|i| char::from_u32(0x3000 + i * 2).unwrap()).collect::<String>()), "(a|b|c|d){0,200}{0,50}x".into()];
    let text = "aab слово2999 ".repeat(20000);
    for p in pats {
        let n: String = p.chars().take(24).collect();
        let t = Instant::now(); let a = regex::Regex::new(&p); let ta = t.elapsed(); let t = Instant::now(); let b = ci_match::Regex::new(&p); let tb = t.elapsed();
        let (mut sa, mut sb, mut r) = (Default::default(), Default::default(), String::from("отвергнут"));
        assert_eq!(a.is_ok(), b.is_ok(), "{n}");
        if let (Ok(a), Ok(b)) = (a, b) { let t = Instant::now(); let x = a.find(&text).map(|m| (m.start(), m.end())); sa = t.elapsed(); let t = Instant::now(); let y = b.find_at(&text, 0); sb = t.elapsed(); r = format!("{x:?} {}", x == y); }
        println!("{n:26} сборка {ta:>10.2?} {tb:>10.2?} поиск {sa:>10.2?} {sb:>10.2?} {r}");
    }
}
