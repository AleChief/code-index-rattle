use crate::Rng;
pub const LIT: &[&str] = &["a","b","c","A","B","k","K","s","S","ſ","\u{212A}","0","7","_","-"," ","\n","\r","\r\n","\t","п","П","р","Р","о","О","ё","Ё","ß","ẞ","İ","ı","σ","ς","Σ","é","中","😀","\u{301}","Процедура","КонецПроцедуры","foo","foobar",".","=","(","\u{0}","\u{85}","\u{2028}","٣","²","\u{200d}"];
const ESC: &[&str] = &[r"\.",r"\(",r"\)",r"\[",r"\]",r"\{",r"\}",r"\*",r"\+",r"\?",r"\|",r"\\",r"\^",r"\$",r"\n",r"\r",r"\t",r"\x41",r"\x{43f}",r"\u043F",r"\U0001F600",r"\-",r"\#",r"\&",r"\~",r"\/",r"\%",r"\ ",r"\a",r"\f",r"\v",r"\xE9"];
const CLS: &[&str] = &[r"\d",r"\D",r"\w",r"\W",r"\s",r"\S",r"\pL",r"\PL",r"\p{Lu}",r"\p{Ll}",r"\P{Ll}",r"\p{Cyrillic}",r"\p{^L}",r"\p{Latin}",r"\p{Greek}",r"\pN",r"\p{Nd}",r"\pP",r"\p{gc=Lu}",r"\p{sc!=Cyrl}",r"\p{Script=Latin}",r"\p{isLu}",r"\p{L u}",r"\p{any}",r"\P{any}",r"\p{ascii}",r"\p{Assigned}",r"\pZ",r"\pS",r"\pM",r"\pC",r"\p{White_Space}"];
const LOOK: &[&str] = &["^","$",r"\b",r"\B",r"\A",r"\z",r"\b{start}",r"\b{end}",r"\<",r"\>",r"\b{start-half}",r"\b{end-half}"];
const POSIX: &[&str] = &["[:alpha:]","[:^alpha:]","[:digit:]","[:space:]","[:upper:]","[:lower:]","[:punct:]","[:word:]","[:xdigit:]","[:cntrl:]","[:ascii:]","[:graph:]","[:print:]","[:blank:]","[:alnum:]","[:^lower:]"];
const REP: &[&str] = &["*","+","?","*?","+?","??","{2}","{0,2}","{1,}","{0}","{1,3}?","{2,}?","{0,1}","{3}","{0,}","{1}"];
const FLAGS: &[&str] = &["i","m","s","x","U","u","R","-i","-m","-s","-x","-U","-u","i-s","ms","is","mR","mR-u","i-u","x-i"];
// куски, чаще всего ломающие разбор
const BAD: &[&str] = &["(","[","{",")","]","}","|","*","?","+","\\","(?","(?i","(?P<a>","(?<a>x)","(?<b","(?=a)","(?!a)","(?<=a)","\\1","\\8","\\q","\\p","\\p{","\\p{Foo}","\\pX","\\x","\\x{","\\x{}","\\x{110000}","\\xZZ","\\uD800","{,2}","{2,1}","{ 1 , 2 }","{99999999999}","[z-a]","[a-\\w]","[\\w-a]","[[:foo:]]","[a","[^","[]","[^]","[]a]","[-a]","[a-]","[a--b]","[a&&b]","[a~~b]","&&","--","#","# c\n","(?#a)","(?-)","(?--i)","(?ii)","(?i-i)","(?z)","(?:","\\b{","\\b{foo}","\\b{2}","\\b{start","\\Q","\\Z","\\G","\\<","\\X","(?)","(?P=a)","(?P>a)","(?P<1a>x)","(?P<a.b[0]>x)","\\p{age=6.0}","\\p{cs}","\\p{sc}","\\p{lc}","\\p{cf}","\\p{isc}","\\p{is}"];

pub fn class_item(r: &mut Rng) -> String {
    match r.below(10) {
        0..=2 => { let l = r.pick(LIT); let c = l.chars().next().unwrap(); if "[]^-&~\\".contains(c) { format!("\\{c}") } else { c.to_string() } }
        3 | 4 => r.pick(&["a-c","а-я","А-Я","a-z","0-9","A-Z","а-п","р-ю","\\x00-\\x7F","ё-ё"," -~","\\n-\\r","k-s","α-ω","Ａ-Ｚ","\u{0}-\u{10ffff}"]).to_string(),
        5 => r.pick(ESC).to_string(),
        6 | 7 => r.pick(CLS).to_string(),
        8 => r.pick(POSIX).to_string(),
        _ => r.pick(&["-"," ","^","#","&","~","]","\\]"]).to_string(),
    }
}
pub fn class(r: &mut Rng, depth: usize) -> String {
    let mut s = String::from("[");
    if r.chance(30) { s.push('^'); }
    if r.chance(5) { s.push_str(r.pick(&["-","]","--","-]"])); }
    for i in 0..1 + r.below(4) {
        if i > 0 && r.chance(15) { s.push_str(r.pick(&["&&","--","~~"])); }
        if depth > 0 && r.chance(15) { s.push_str(&class(r, depth - 1)); } else { s.push_str(&class_item(r)); }
    }
    s.push(']');
    s
}
pub fn gen_re(r: &mut Rng, depth: usize) -> String {
    let mut s = String::new();
    let n = 1 + r.below(4);
    for _ in 0..n {
        let mut atom = match r.below(20) {
            0..=6 => { let l = r.pick(LIT); if l.len() == 1 && ".([{*+?|)]}^$\\".contains(l) { format!("\\{l}") } else { l.to_string() } }
            7 => r.pick(ESC).to_string(),
            8 | 9 => r.pick(CLS).to_string(),
            10 => ".".to_string(),
            11 | 12 => class(r, 2),
            13 | 14 => r.pick(LOOK).to_string(),
            15..=18 if depth > 0 => {
                let k = r.below(4);
                let inner = (0..=k).map(|_| if r.chance(8) { String::new() } else { gen_re(r, depth - 1) }).collect::<Vec<_>>().join("|");
                match r.below(6) { 0 | 1 => format!("({inner})"), 2 | 3 => format!("(?:{inner})"), 4 => format!("(?{}:{inner})", r.pick(FLAGS)), _ => format!("(?P<n{}>{inner})", r.below(1000)) }
            }
            19 if r.chance(30) => format!("(?{})", r.pick(FLAGS)),
            _ => "a".to_string(),
        };
        if r.chance(30) { atom.push_str(r.pick(REP)); if r.chance(4) { atom.push_str(r.pick(REP)); } }
        s.push_str(&atom);
    }
    if depth > 0 && r.chance(12) { s.push('|'); s.push_str(&gen_re(r, depth - 1)); }
    s
}
pub fn mutate(r: &mut Rng, s: String) -> String {
    let mut v: Vec<char> = s.chars().collect();
    for _ in 0..1 + r.below(3) {
        let at = r.below(v.len() + 1);
        match r.below(3) {
            0 if at < v.len() => { v.remove(at); }
            _ => { let b: Vec<char> = r.pick(BAD).chars().collect(); for (i, c) in b.into_iter().enumerate() { v.insert(at + i, c); } }
        }
    }
    v.into_iter().collect()
}
pub fn gen_text(r: &mut Rng, pat: &str, big: bool) -> String {
    let mut s = String::new();
    let pc: Vec<char> = pat.chars().collect();
    let n = if big { 100 + r.below(400) } else { r.below(14) };
    for _ in 0..n {
        match r.below(6) {
            0 if !pc.is_empty() => s.push(pc[r.below(pc.len())]),
            1 => { let c = r.pick(LIT).chars().next().unwrap(); for _ in 0..r.below(5) { s.push(c); } }
            2 => { let l = r.pick(LIT); s.push_str(&if r.chance(50) { l.to_uppercase() } else { l.to_lowercase() }); }
            _ => s.push_str(r.pick(LIT)),
        }
    }
    s
}
pub fn collect_ours(re: &ci_match::Regex, s: &mut ci_match::Searcher, t: &str, owned: bool) -> Vec<(usize, usize)> {
    // те же правила, что у find_iter: пустое совпадение впритык к прошлому пропускается
    let mut out = vec![]; let mut at = 0; let mut last = None;
    while at <= t.len() {
        let f = if owned { s.find_at(t, at) } else { re.find_at(t, at) };
        let Some((a, b)) = f else { break };
        if a == b && Some(b) == last { at = b + 1; while at < t.len() && !t.is_char_boundary(at) { at += 1; } continue; }
        out.push((a, b)); at = b; last = Some(b);
    }
    out
}
