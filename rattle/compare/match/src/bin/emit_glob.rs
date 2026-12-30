use std::fmt::Write; use fuzz::Rng;
const ROWS: &[(&str, &str, bool)] = include!("../glob_rows.rs");
const P: &[&str] = &["*","*","**","**/","/**","/**/","?","/","/",".","..","a","b","src",".rs",".bsl","ж","Модуль","[ab]","[!a]","[а-я]","[ж]","[!ж]","[a-c]","[]a]","[a-]","{a,b}","{*.rs,*.bsl}","{,a}","{}","{{a,b},c}","{**/a,b/**}","\\*","{a,**}","***","[a-ж]"];
const T: &[&str] = &["a","b","c","/","/",".","..","src","rs",".rs",".bsl","ж","Модуль","я","-","]"," ","*"];
fn real(p: &str, t: &str) -> (bool, bool) { let g = globset::Glob::new(p).unwrap(); let s = globset::GlobSetBuilder::new().add(g.clone()).build().unwrap(); (g.compile_matcher().is_match(t), s.is_match(t)) }
fn main() {
    let mut o = String::from("const GLOBSET: &[Case] = &[\n"); let (mut n, mut bad) = (0, 0);
    let mut row = |o: &mut String, p: &str, t: &str| { let (a, b) = real(p, t); writeln!(o, "    ({p:?}, {t:?}, {a}, {b}),").unwrap(); (a, b) };
    for (p, t, w) in ROWS { let (a, _) = row(&mut o, p, t); n += 1; if a != *w { bad += 1; eprintln!("{p} {t} {w} {a}"); } }
    eprintln!("из тестов globset {n}, не совпало с эталоном {bad}");
    o.push_str("];\n\nconst OWN: &[Case] = &[\n");
    for (p, ts) in [("**/*.md", &["CHANGELOG.md", "docs/audit.md", "src/main.rs", ""][..]), ("crates/**/mod.rs", &["crates/mod.rs", "crates/core/src/mod.rs", "crates/xmod.rs"]), ("**/*.{md,toml}", &["Cargo.toml", "crates/core/Cargo.toml", "a.rs"]), ("*/*.md", &["CHANGELOG.md", "a/b/c.md"]), ("*.md", &["a/b/c.md", "c.MD"]), ("src/*.rs", &["src/a.rs", "src/a/b.rs"]), ("*.bak", &["old/x.bak", "x.bak2"]), ("Catalogs/*/Ext/ObjectModule.bsl", &["Catalogs/Контрагенты/Ext/ObjectModule.bsl", "Catalogs/A/Forms/B/Ext/ObjectModule.bsl"]), ("**/Модуль.bsl", &["Модуль.bsl", "а/Модуль.bsl", "а/НеМодуль.bsl"]), ("Модул?.bsl", &["Модуль.bsl"]), ("Модул??.bsl", &["Модуль.bsl"]), ("Модул[ья].bsl", &["Модуль.bsl", "Модуля.bsl"]), ("**/..", &["..", "a/.."]), ("*..", &["a/..", ".."]), ("**/*.", &["a/..", "a."]), ("**", &["", "a/b"]), ("", &["", "a"]), ("a\\*b", &["a*b", "axb"]), ("a\\b", &["ab", "a\\b"]), ("Ф*", &["Форма", "форма"])] {
        for t in ts { row(&mut o, p, t); }
    }
    o.push_str("];\n\n/// Случайные шаблоны фаззинга.\nconst RANDOM: &[Case] = &[\n");
    let mut r = Rng(20261224); let mut k = 0;
    while k < 300 { let m = 2 + r.below(4); let p: String = (0..m).map(|_| r.pick(P)).collect(); if globset::Glob::new(&p).and_then(|g| globset::GlobSetBuilder::new().add(g).build()).is_err() { continue }
        let m = r.below(6); let t: String = (0..m).map(|_| r.pick(T)).collect(); let (a, b) = real(&p, &t); if a == b && !a && r.chance(85) { continue } k += 1; row(&mut o, &p, &t); }
    o.push_str("];\n\n/// Отвергнутые шаблоны и текст ошибки.\nconst ERRORS: &[(&str, &str)] = &[\n");
    for p in ["[", "[]", "[!", "[!]", "[z-a]", "[z--]", "[я-а]", "{", "}", "{a,b", "a}", "{a,{b}", "a\\", "[a", "src/{*.rs"] { match globset::Glob::new(p) { Err(e) => writeln!(o, "    ({p:?}, {:?}),", e.to_string()).unwrap(), Ok(_) => eprintln!("годен {p}") } }
    o.push_str("];\n"); print!("{o}");
}
