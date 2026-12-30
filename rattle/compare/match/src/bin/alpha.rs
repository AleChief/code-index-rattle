// Много разных классов: алфавит и число групп.
fn main() {
    let base = 0x4000u32;
    let mut p = String::new();
    for bit in 0..17 { p.push('['); let mut i = 0u32; while i < 1 << 17 { let a = i | 1 << bit; if a < 1 << 17 { p.push_str(&format!("\\x{{{:x}}}-\\x{{{:x}}}", (base + 0xC000) + a, base + 0xC000 + a + (1 << bit) - 1)); } i += 2 << bit; } p.push(']'); }
    println!("шаблон {} байт", p.len());
    let t = std::time::Instant::now(); println!("наш {:?} {:?}", ci_match::Regex::new(&p).map(|_| ()).map_err(|e| e.chars().take(100).collect::<String>()), t.elapsed());
    let t = std::time::Instant::now(); println!("их {:?} {:?}", regex::Regex::new(&p).map(|_| ()).map_err(|e| e.to_string().chars().take(100).collect::<String>()), t.elapsed());
    for n in [100usize, 300, 1000, 3000] {
        let p: String = (0..n).map(|i| format!("[\\x{{{:x}}}-\\x{{{:x}}}]", 0x400 + i, 0x400 + i * 2 + 1)).collect();
        let t = std::time::Instant::now(); let a = ci_match::Regex::new(&p); let ta = t.elapsed();
        println!("{n} классов: наш {:?} {ta:?}, их {}", a.is_ok(), regex::Regex::new(&p).is_ok());
        let p: String = (0..n).map(|i| format!("[^{}\\W]", char::from_u32(0x400 + i as u32).unwrap())).collect();
        println!("{n} классов с \\W: наш {:?}, их {}", ci_match::Regex::new(&p).is_ok(), regex::Regex::new(&p).is_ok());
    }
}
