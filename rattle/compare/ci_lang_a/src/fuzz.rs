//! fuzz ЯЗЫК СПИСОК НАЧАЛО СКОЛЬКО [ПАПКА]: портит файлы из списка и разбирает их в потоке со стеком 2 МБ.
//! НАЧАЛО — число для случайных правок. В ПАПКУ пишутся испорченные файлы, чтобы сверить их `compare.py`,
//! и те, на которых порт запаниковал (`panicN`).
use std::time::Instant;
struct Rng(u64);
impl Rng { fn next(&mut self, n: usize) -> usize { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; if n == 0 { 0 } else { (self.0 % n as u64) as usize } } }
const BITS: [&str; 62] = ["(", ")", "[", "]", "{", "}", "<", ">", "\"", "'", "`", "\"\"\"", "'''", "/*", "*/", "//", "#", "\\", "\\\n", "\n", "\r\n", "\t", " ", "@", ":", ";", ",", ".", "*", "=", ":=", "->", "::", "...", "f\"", "f'''{", "rb'", "é", "变", "\u{2028}", "\0", "\u{1F600}", "$", "\x0c", "def ", "class ", "func ", "type ", "case ", "new ", "import ", "enum ", "record ", "interface ", "lambda ", "print ", "match ", "async ", "var (", "if x:\n", "static ", "return "];
fn cut(s: &str, mut at: usize) -> usize { while at < s.len() && !s.is_char_boundary(at) { at += 1 } at.min(s.len()) }
fn mutate(s: &str, r: &mut Rng) -> String {
    let mut t = s.to_string();
    if r.next(3) == 0 { let at = cut(&t, r.next(t.len() + 1)); t.truncate(at); }
    if r.next(4) == 0 { let at = cut(&t, r.next(t.len() + 1)); t = t[at..].to_string(); }
    for _ in 0..r.next(6) {
        let at = cut(&t, r.next(t.len() + 1));
        match r.next(4) {
            0 => { let e = cut(&t, at + r.next(40)); t.replace_range(at..e, ""); }
            1 => { let e = cut(&t, at + r.next(200)); let p = t[at..e].to_string(); let to = cut(&t, r.next(t.len() + 1)); t.insert_str(to, &p); }
            _ => { t.insert_str(at, BITS[r.next(BITS.len())]); }
        }
    }
    t
}
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (lang, list, seed, count) = (a[1].clone(), std::fs::read_to_string(&a[2]).unwrap(), a[3].parse::<u64>().unwrap(), a[4].parse::<usize>().unwrap());
    let save = a.get(5).cloned();
    let files: Vec<String> = list.lines().map(|l| l.to_string()).collect();
    let h = std::thread::Builder::new().stack_size(2 << 20).spawn(move || {
        let mut r = Rng(seed * 7919 + 12345);
        let mut worst = (0.0f64, String::new(), 0usize);
        let (mut bad, mut n, mut bytes) = (0, 0, 0usize);
        while n < count {
            let f = &files[r.next(files.len())];
            let s = match std::fs::read_to_string(f) { Ok(s) => s, Err(_) => continue };
            if s.len() > 60_000 || s.is_empty() { continue }
            let t = mutate(&s, &mut r);
            n += 1; bytes += t.len();
            let path = f.clone();
            let start = Instant::now();
            let res = std::panic::catch_unwind(|| ci_lang_a::parse(&lang, &t, &path));
            let ns = start.elapsed().as_nanos() as f64 / (t.len() as f64 + 2000.0);
            if ns > worst.0 { worst = (ns, f.clone(), t.len()); }
            if res.is_err() { bad += 1; if let Some(d) = &save { std::fs::write(format!("{d}/panic{bad}"), &t).unwrap(); } eprintln!("ПАНИКА {f}"); if bad > 5 { break } }
            else if let Some(d) = &save { let ext = f.rsplit('.').next().unwrap(); std::fs::write(format!("{d}/{n:06}.{ext}"), &t).unwrap(); }
        }
        println!("{lang}: разобрано {n}, байт {bytes}, паник {bad}, худшее {:.0} нс/байт на {} байтах ({})", worst.0, worst.2, worst.1);
    }).unwrap();
    h.join().unwrap();
}
