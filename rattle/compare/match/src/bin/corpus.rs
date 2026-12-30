// Все совпадения на настоящих исходниках.
fn walk(d: &std::path::Path, out: &mut Vec<String>) {
    for e in std::fs::read_dir(d).unwrap().flatten() { let p = e.path();
        if p.is_symlink() { continue; }
        if p.is_dir() { if !["target",".git"].contains(&p.file_name().unwrap().to_str().unwrap_or("")) { walk(&p, out); } }
        else if let Some(x) = p.extension() { if ["rs","rt","md","bsl","ts","py"].contains(&x.to_str().unwrap_or("")) { if let Ok(s) = std::fs::read_to_string(&p) { out.push(s); } } } }
}
fn main() {
    let mut files = vec![]; for d in std::env::args().skip(1) { walk(std::path::Path::new(&d), &mut files); }
    let pats = ["fn main","(?i)запрос","(?i)процедура\\s+\\w+","fn\\s+\\w+_with\\w*\\(","\\w+\\s*=\\s*\\d+;","^\\s*pub fn","(?i)(todo|fixme|xxx)","[А-Я][а-я]+[А-Я]\\w+\\(","TODO|FIXME","\\bunwrap\\(\\)","(\\w+)\\.(\\w+)\\.(\\w+)\\(","нетТакогоСлова","(?i)нетТакогоСлова","\\d{4}-\\d{2}-\\d{2}","^$","[^\\x00-\\x7F]{40}","(a|b)*z{9}","(?i)select.*from", ".*foo.*bar$"];
    let (mut n, mut found, mut bad) = (0u64, 0u64, 0u64);
    for p in pats { let t = regex::RegexBuilder::new(p).multi_line(true).build().unwrap(); let o = ci_match::Regex::with_options(p, true, false).unwrap(); let mut s = o.searcher();
        for f in &files { let mut mine = vec![]; let mut at = 0; let mut last = None;
            while at <= f.len() { let Some((a, b)) = s.find_at(f, at) else { break }; if a == b && Some(b) == last { at = b + 1; while at < f.len() && !f.is_char_boundary(at) { at += 1; } continue; } mine.push((a, b)); at = b; last = Some(b); }
            let want: Vec<_> = t.find_iter(f).map(|m| (m.start(), m.end())).collect(); n += 1; found += want.len() as u64; if want != mine { bad += 1; println!("{p} {} {}", want.len(), mine.len()); } } }
    println!("файлов {}, сравнений {n}, совпадений {found}, расхождений {bad}", files.len());
}
