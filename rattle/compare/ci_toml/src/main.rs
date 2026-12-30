use ci_json::Json;
use std::path::{Path, PathBuf};

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut v: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    v.sort();
    for p in v { if p.is_dir() { walk(&p, out) } else if p.extension().map_or(false, |e| e == "toml") { out.push(p) } }
}
fn fjson(f: f64) -> Json {
    if f.is_nan() { Json::text("nan") } else if f == f64::INFINITY { Json::text("inf") } else if f == f64::NEG_INFINITY { Json::text("-inf") } else { Json::Float(f) }
}
fn conv(v: &toml::Value) -> Json {
    match v {
        toml::Value::String(s) => Json::text(s),
        toml::Value::Integer(i) => Json::Int(*i),
        toml::Value::Float(f) => fjson(*f),
        toml::Value::Boolean(b) => Json::Bool(*b),
        toml::Value::Datetime(d) => Json::String(d.to_string()),
        toml::Value::Array(a) => Json::Array(a.iter().map(conv).collect()),
        toml::Value::Table(t) => conv_t(t),
    }
}
fn conv_t(t: &toml::Table) -> Json { Json::Object(t.iter().map(|(k, v)| (k.clone(), conv(v))).collect()) }
fn sorted(j: &Json) -> Json {
    match j {
        Json::Array(a) => Json::Array(a.iter().map(sorted).collect()),
        Json::Object(o) => { let mut v: Vec<_> = o.iter().map(|(k, x)| (k.clone(), sorted(x))).collect(); v.sort_by(|a, b| a.0.cmp(&b.0)); Json::Object(v) }
        x => x.clone(),
    }
}
/// Сравнение: 0 — совпало, 1 — только порядок, 2 — значение, 3 — текст ошибки, 4 — принято/отклонено
fn compare(text: &str) -> (u8, String) {
    let ours = ci_toml::parse(text);
    let theirs: Result<toml::Table, _> = toml::from_str(text);
    match (ours, theirs) {
        (Ok(a), Ok(b)) => { let b = conv_t(&b); let (x, y) = (format!("{a:?}"), format!("{b:?}"));
            if x == y { (0, String::new()) } else if format!("{:?}", sorted(&a)) == format!("{:?}", sorted(&b)) { (1, format!("{x}\n{y}")) } else { (2, format!("{x}\n{y}")) } }
        (Err(a), Err(b)) => { let b = b.to_string(); if a == b { (0, String::new()) } else { (3, format!("--ours\n{a}\n--toml\n{b}")) } }
        (Ok(a), Err(b)) => (4, format!("ours ok {a:?}\ntoml err {b}")),
        (Err(a), Ok(b)) => (4, format!("ours err {a}\ntoml ok {b:?}")),
    }
}
fn tagged(v: &serde_json::Value) -> Json {
    match v {
        serde_json::Value::Array(a) => Json::Array(a.iter().map(tagged).collect()),
        serde_json::Value::Object(o) => {
            if o.len() == 2 && o.get("type").map_or(false, |t| t.is_string()) && o.get("value").map_or(false, |t| t.is_string()) {
                let t = o["type"].as_str().unwrap(); let s = o["value"].as_str().unwrap();
                return match t {
                    "string" => Json::text(s), "integer" => Json::Int(s.parse().unwrap()),
                    "float" => match s { "inf" | "+inf" => Json::text("inf"), "-inf" => Json::text("-inf"), "nan" | "+nan" | "-nan" => Json::text("nan"), _ => Json::Float(s.parse().unwrap()) },
                    "bool" => Json::Bool(s == "true"),
                    _ => { let d: toml::value::Datetime = s.parse().unwrap(); Json::String(d.to_string()) }
                };
            }
            Json::Object(o.iter().map(|(k, v)| (k.clone(), tagged(v))).collect())
        }
        _ => panic!(),
    }
}
struct Rng(u64);
impl Rng { fn next(&mut self) -> u64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; self.0 }
 fn below(&mut self, n: usize) -> usize { (self.next() >> 11) as usize % n.max(1) } }

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args[1].as_str() {
        "refusals" => { let cases: &[(&str, &str)] = include!("cases.rs"); for (text, want) in cases {
            let m = match toml::from_str::<toml::Table>(text) { Ok(_) => { println!("ПРИНЯТО {text:?}"); continue } Err(e) => e.to_string() };
            let l: Vec<&str> = m.split('\n').collect(); let mut o = l[0].replace("TOML parse error at line ", "").replace(", column ", ":");
            for x in &l[4..] { if !x.is_empty() { o.push_str(" | "); o.push_str(x); } }
            if o != *want { println!("({text:?}, {o:?}),") } } }
        "edit1" => for t in ["\u{feff}[[paths]]\r\npath = '/a' # x\r\n\r\n# y\r\n[z]\r\n", "[[paths]]\na.x = 1\nb = 2\na.y = 3\npath = '/a'\n", "[[paths]]\n# c\nlanguage = 'go' # d\npath = '/a'\n", "[[paths]]\npath = '/a'\nlanguage.x = 1\n"] {
            println!("{t:?}\n  наш  {:?}\n  edit {:?}", ci_toml::set_in_tables(t, "paths", "path", "/a", "language", "bsl"), edit_ref(t, "/a")); },
        "corpus" => corpus(Path::new(&args[2])),
        "fuzz" => fuzz(Path::new(&args[2]), args[3].parse().unwrap(), args[4].parse().unwrap()),
        "edit" => edit(args[2].parse().unwrap(), args[3].parse().unwrap(), args.len() > 4),
        "print" => print(args[2].parse().unwrap(), args[3].parse().unwrap()),
        "big" => { let mut f = Vec::new(); walk(Path::new(&args[2]), &mut f); for p in f { let t = std::fs::read_to_string(&p).unwrap(); let a = std::time::Instant::now(); let x = ci_toml::parse(&t).is_ok(); let a = a.elapsed(); let b = std::time::Instant::now(); let y = toml::from_str::<toml::Table>(&t).is_ok(); println!("{} {} КиБ: {x} {a:?}; toml {y} {:?}", p.file_name().unwrap().to_str().unwrap(), t.len() / 1024, b.elapsed()); } }
        _ => panic!(),
    }
}
fn corpus(dir: &Path) {
    let list = std::fs::read_to_string(dir.join("files-toml-1.0.0")).unwrap();
    let (mut vo, mut vn, mut io, mut inn, mut same, mut n, mut bad_utf) = (0, 0, 0, 0, 0, 0, 0);
    let mut toml_v = 0; let mut toml_i = 0;
    for name in list.lines().filter(|l| l.ends_with(".toml")) {
        let bytes = std::fs::read(dir.join(name)).unwrap();
        let valid = name.starts_with("valid/");
        let text = match String::from_utf8(bytes) { Ok(t) => t, Err(_) => { bad_utf += 1; assert!(!valid); inn += 1; io += 1; toml_i += 1; continue } };
        let ours = ci_toml::parse(&text);
        let theirs = toml::from_str::<toml::Table>(&text);
        if valid {
            vn += 1;
            let want: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join(name).with_extension("json")).unwrap()).unwrap();
            let want = format!("{:?}", sorted(&tagged(&want)));
            let ok = ours.as_ref().map_or(false, |j| format!("{:?}", sorted(j)) == want);
            if ok { vo += 1 } else { println!("VALID FAIL {name}: ours={ours:?}\nwant={want}") }
            if theirs.map_or(false, |j| format!("{:?}", sorted(&conv_t(&j))) == want) { toml_v += 1 }
        } else {
            inn += 1;
            if ours.is_err() { io += 1 } else { println!("INVALID ACCEPTED {name} (toml: {})", if theirs.is_err() { "err" } else { "ok" }) }
            if theirs.is_err() { toml_i += 1 }
        }
        n += 1;
        let (c, d) = compare(&text);
        if c == 0 { same += 1 } else { println!("DIFF{c} {name}\n{d}") }
    }
    println!("toml-test 1.0.0: valid {vo}/{vn} (toml {toml_v}), invalid {io}/{inn} (toml {toml_i}; не UTF-8: {bad_utf}); полностью как toml: {same}/{n}");
}
const BITS: &[&str] = &["\"", "'", "\"\"\"", "'''", "[", "]", "[[", "]]", "{", "}", "=", ".", ",", "#", "\n", "\r\n", "\r", "\\", "\\u00e9", "\\U0001F600", "\\uD800", "_", "0", "1", "9", "+", "-", "e", "E5", "inf", "nan", "true", "false", "0x", "0o7", "0b1", "1979-05-27", "07:32:00", "T", "Z", "+03:00", ".5", " ", "\t", "é", "日", "\u{1}", "\u{7f}", "a", "a.b", "[a]\n", "[a.b]\n", "[[a]]\n", "a = 1\n", "a.b = 2\n", "b = {a.b = 1, c = 2}\n", "\u{feff}", ":", "9223372036854775808", "1e999", "-1e999", "t", "f", "0_1", "1__2", "\\\n"];
fn mutate(rng: &mut Rng, seeds: &[String]) -> String {
    let base = &seeds[rng.below(seeds.len())];
    let mut chars: Vec<char> = base.chars().collect();
    if chars.len() > 400 { let s = rng.below(chars.len() - 400); chars = chars[s..s + 400].to_vec(); }
    for _ in 0..1 + rng.below(4) {
        let p = rng.below(chars.len() + 1);
        match rng.below(6) {
            0 if p < chars.len() => { chars.remove(p); }
            1 if p < chars.len() => { let q = rng.below(chars.len()); chars.swap(p, q); }
            2 => { chars.truncate(p); }
            3 => { let o = &seeds[rng.below(seeds.len())]; let lines: Vec<&str> = o.split_inclusive('\n').collect(); if !lines.is_empty() { let l: Vec<char> = lines[rng.below(lines.len())].chars().collect(); let mut b = p; while b > 0 && chars[b - 1] != '\n' { b -= 1 } chars.splice(b..b, l); } }
            _ => { let b: Vec<char> = BITS[rng.below(BITS.len())].chars().collect(); chars.splice(p..p, b); }
        }
    }
    chars.into_iter().collect()
}
fn random_doc(rng: &mut Rng) -> String {
    let mut s = String::new();
    for _ in 0..rng.below(14) { s.push_str(BITS[rng.below(BITS.len())]); if rng.below(5) == 0 { s.push('\n') } }
    s
}
fn grammar_doc(rng: &mut Rng) -> String {
    let keys = ["a", "b", "c", "a.b", "a.c", "b.a", "a.b.c", "\"a\"", "c.d", "b.a.c"];
    let vals = ["1", "\"x\"", "{}", "{a = 1}", "{a.b = 1, a.c = 2}", "[]", "[{a=1}]", "1.5", "1979-05-27", "{a = {b = 1}, a.c = 2}", "{a.b=1, a=2}", "{a.b.c=1, a.b.d=3}"];
    let mut s = String::new();
    for _ in 0..1 + rng.below(8) {
        let k = keys[rng.below(keys.len())];
        match rng.below(5) { 0 | 1 => s.push_str(&format!("[{k}]\n")), 2 => s.push_str(&format!("[[{k}]]\n")), _ => s.push_str(&format!("{k} = {}\n", vals[rng.below(vals.len())])) }
    }
    s
}
fn fuzz(dir: &Path, seed: u64, count: usize) {
    let mut files = Vec::new(); walk(dir, &mut files);
    let seeds: Vec<String> = files.iter().filter_map(|p| std::fs::read(p).ok().and_then(|b| String::from_utf8(b).ok())).collect();
    let mut rng = Rng(seed | 1); for _ in 0..10 { rng.next(); }
    let mut c = [0usize; 5]; let mut ok = 0; let mut shown = [0; 5];
    for i in 0..count {
        let t = match i % 4 { 0 | 1 => mutate(&mut rng, &seeds), 2 => random_doc(&mut rng), _ => grammar_doc(&mut rng) };
        let (k, d) = compare(&t); c[k as usize] += 1;
        if k == 0 && ci_toml::parse(&t).is_ok() { ok += 1 }
        if k > 0 && shown[k as usize] < 4 { shown[k as usize] += 1; println!("DIFF{k} {t:?}\n{d}\n") }
    }
    println!("всего {count}: совпало {} (из них верных {ok}), порядок {}, значение {}, текст ошибки {}, принято/отклонено {}", c[0], c[1], c[2], c[3], c[4]);
}
fn edit_ref(text: &str, target: &str) -> Result<Option<String>, String> {
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| e.to_string())?;
    let paths = doc.get_mut("paths").ok_or("NoList")?.as_array_of_tables_mut().ok_or("NotTables")?;
    let mut done = false;
    for e in paths.iter_mut() {
        if e.get("path").and_then(|v| v.as_str()) == Some(target) { e.insert("language", toml_edit::value("bsl")); done = true; break; }
    }
    Ok(if done { Some(doc.to_string()) } else { None })
}
fn edit(seed: u64, count: usize, spaced: bool) {
    let mut rng = Rng(seed | 1); for _ in 0..10 { rng.next(); }
    let lines = ["# комментарий\n", "\n", "  \n", "\t# отступ\n", "[daemon]\n", "[daemon.x]\n", "http_port = 8009\n", "host   =   \"127.0.0.1\"  # хвост\n", "a.b = 1\n", "list = [\n  1, # раз\n  2,\n]\n", "[[paths]]\n", "[[paths]] # тут\n", if spaced { "  [[ paths ]]\n" } else { "  [[paths]]\n" }, "path = \"/a\"\n", "path = '/a' # путь\n", "path = \"/b\"\n", "  path=\"/a\"\n", "alias = \"x\"\n", "[paths.sub]\n", "[[cache_targets]]\n", "url = \"http://x\"\n", "inline = { x = 1,y = 2 }\n"];
    let (mut same, mut n, mut some, mut tail) = (0, 0, 0, 0);
    for _ in 0..count {
        let mut t = String::new();
        for _ in 0..rng.below(14) { t.push_str(lines[rng.below(lines.len())]); }
        if rng.below(4) == 0 { t.pop(); }
        let ours = match ci_toml::set_in_tables(&t, "paths", "path", "/a", "language", "bsl") {
            Ok(x) => Ok(x), Err(ci_toml::EditError::Syntax(e)) => Err(e), Err(e) => Err(format!("{e:?}")) };
        let r = edit_ref(&t, "/a"); n += 1;
        if let Ok(Some(_)) = &r { some += 1 }
        let trim = |x: &Result<Option<String>, String>| format!("{x:?}").replace("\\n\"))", "\"))"); if ours == r { same += 1 } else if trim(&ours) == trim(&r) { tail += 1; } else if n - same - tail < 5 { println!("DIFF {t:?}\nours {ours:?}\nedit {r:?}\n") }
    }
    println!("правка: {same}/{n} совпало, из них вписано {some}; только перевод строки в конце: {tail}");
}
fn rand_json(rng: &mut Rng, d: usize) -> serde_json::Value {
    use serde_json::Value as V;
    let strs = ["", "a", "a b", "it's", "say \"hi\"", "C:\\x", "C:\\it's", "a\nb", "a\r\nb", "\t", "\u{1}", "\u{7f}\"", "'''", "\"\"\"", "\"\"\"'''\n", "é\\\n", "\n", "a\"\"\"\\", "\u{8}\u{c}", "''\\", "\"\"\"\" \n '''"];
    match rng.below(if d > 3 { 6 } else { 9 }) {
        0 => V::Bool(rng.below(2) == 0), 1 => V::from(rng.next() as i64 >> rng.below(64)), 2 => V::from([1.5, 0.0, -0.0, 1e300, 1e-7, 3.0, -2.25e10][rng.below(7)]),
        3 | 4 | 5 => if rng.below(60) == 0 { V::Null } else { V::from(strs[rng.below(strs.len())]) },
        6 => V::Array((0..rng.below(4)).map(|_| rand_json(rng, d + 1)).collect()),
        7 => V::Array((0..rng.below(4)).map(|_| rand_obj(rng, d + 1)).collect()),
        _ => rand_obj(rng, d + 1),
    }
}
fn rand_obj(rng: &mut Rng, d: usize) -> serde_json::Value {
    let keys = ["a", "b", "c d", "x.y", "", "it's", "q\"", "q\"'", "back\\", "n\nl", "é", "a-b_1", "\t", "\"\t"];
    let mut m = serde_json::Map::new();
    for _ in 0..rng.below(5) { m.insert(keys[rng.below(keys.len())].to_string(), rand_json(rng, d)); }
    serde_json::Value::Object(m)
}
fn to_ours(v: &serde_json::Value) -> Json {
    match v { serde_json::Value::Null => Json::Null, serde_json::Value::Bool(b) => Json::Bool(*b),
        serde_json::Value::Number(n) => if let Some(i) = n.as_i64() { Json::Int(i) } else { Json::Float(n.as_f64().unwrap()) },
        serde_json::Value::String(s) => Json::text(s), serde_json::Value::Array(a) => Json::Array(a.iter().map(to_ours).collect()),
        serde_json::Value::Object(o) => Json::Object(o.iter().map(|(k, v)| (k.clone(), to_ours(v))).collect()) }
}
fn print(seed: u64, count: usize) {
    let mut rng = Rng(seed | 1); for _ in 0..10 { rng.next(); }
    let (mut same, mut back, mut errs) = (0, 0, 0); let mut shown = 0;
    for i in 0..count {
        let v = if i % 50 == 0 { rand_json(&mut rng, 0) } else { rand_obj(&mut rng, 0) };
        let j = to_ours(&v);
        let a = ci_toml::to_text(&j); let b = toml::to_string(&v).map_err(|e| e.to_string());
        if a.is_err() { errs += 1 }
        if a == b { same += 1 } else if shown < 6 { shown += 1; println!("DIFF {v}\nours {a:?}\ntoml {b:?}\n") }
        if let Ok(t) = &a { match ci_toml::parse(t) { Ok(p) if format!("{:?}", sorted(&p)) == format!("{:?}", sorted(&j)) => back += 1, o => if shown < 6 { shown += 1; println!("BACK {v}\n{t}\n{o:?}") } } }
    }
    println!("запись: {same}/{count} как toml::to_string, отказов {errs}, читается обратно {back}");
}
