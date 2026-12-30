use std::time::Instant;
fn walk(d: &std::path::Path, out: &mut Vec<String>) {
    for e in std::fs::read_dir(d).unwrap().flatten() { let p = e.path();
        if p.is_symlink() { continue; }
        if p.is_dir() { if !["target",".git"].contains(&p.file_name().unwrap().to_str().unwrap_or("")) { walk(&p, out); } }
        else if let Some(x) = p.extension() { if ["rs","rt","md","bsl","ts","py"].contains(&x.to_str().unwrap_or("")) { if let Ok(s) = std::fs::read_to_string(&p) { out.push(s); } } } }
}
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut files = vec![]; for d in &a[1..] { walk(std::path::Path::new(d), &mut files); }
    let total: usize = files.iter().map(|f| f.len()).sum(); println!("файлов {}, {:.1} МБ", files.len(), total as f64 / 1e6);
    let pats = ["fn main","(?i)запрос","(?i)процедура\\s+\\w+","fn\\s+\\w+_with\\w*\\(","\\w+\\s*=\\s*\\d+;","^\\s*pub fn","(?i)(todo|fixme|xxx)","[А-Я][а-я]+[А-Я]\\w+\\(","TODO|FIXME","\\bunwrap\\(\\)","(\\w+)\\.(\\w+)\\.(\\w+)\\(","нетТакогоСлова","(?i)нетТакогоСлова","\\d{4}-\\d{2}-\\d{2}","^$","[^\\x00-\\x7F]{40}","(a|b)*z{9}","(?i)select.*from", ".*foo.*bar$"];
    println!("{:32} {:>9} {:>9} {:>6} | {:>9} {:>9} {:>6} | {:>9} {:>9}", "шаблон", "файлы их", "наш", "раз", "строки их", "наш", "раз", "find их", "наш");
    for p in pats {
        let t = regex::RegexBuilder::new(p).multi_line(true).build().unwrap(); let o = ci_match::Regex::with_options(p, true, false).unwrap(); let mut s = o.searcher();
        let ms = |f: &mut dyn FnMut() -> usize| { let t = Instant::now(); let n = f(); (t.elapsed().as_secs_f64() * 1e3, n) };
        let (a1, n1) = ms(&mut || files.iter().filter(|f| t.is_match(f)).count());
        let (a2, n2) = ms(&mut || files.iter().filter(|f| s.is_match(f)).count());
        let (b1, m1) = ms(&mut || files.iter().map(|f| f.lines().filter(|l| t.is_match(l)).count()).sum());
        let (b2, m2) = ms(&mut || files.iter().map(|f| f.lines().filter(|l| s.is_match(l)).count()).sum());
        let (b3, m3) = ms(&mut || files.iter().map(|f| f.lines().filter(|l| o.is_match(l)).count()).sum());
        let (c1, k1) = ms(&mut || files.iter().map(|f| t.find_iter(f).count()).sum());
        let (c2, k2) = ms(&mut || files.iter().map(|f| { let mut at = 0; let mut n = 0; while let Some((_, e)) = s.find_at(f, at) { n += 1; if n > 1 && e == at { at += 1; } else { at = e; } if at >= f.len() { break; } } n }).sum());
        println!("{p:32} {a1:9.1} {a2:9.1} {:6.1} | {b1:9.1} {b2:9.1} {:6.1} (Regex {b3:.0}) | {c1:9.1} {c2:9.1} {}", a2 / a1, b2 / b1, if (n1, m1, m1) == (n2, m2, m3) { format!("ok {n1} {m1} {k1}/{k2}") } else { format!("РАСХОЖДЕНИЕ {n1}/{n2} {m1}/{m2}") });
    }
}
