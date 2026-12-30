// Дифференциальный фаззинг: ci_match::Glob против globset.
use fuzz::Rng;
const P: &[&str] = &["*","*","**","**/","/**","/**/","?","/","/",".","..","a","b","src","rs",".rs",".bsl","ж","Модуль","[ab]","[!a]","[^/]","[а-я]","[ж]","[!ж]","[a-c]","[]a]","[-a]","[a-]","[!]]","{a,b}","{*.rs,*.bsl}","{","}",",","{,a}","{}","{{a,b},c}","{**/a,b/**}","\\","\\*","\\[","\\{","[","]","[b-a]"," ","-","_","&&","~~","{a,**}","{**}","***","[a-ж]"];
const T: &[&str] = &["a","b","c","/","/",".","..","src","rs",".rs",".bsl","ж","Модуль","я","-","]","[","{","}",","," ","\\","*","\n","&","а.b"];
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut r = Rng(args[1].parse::<u64>().unwrap().wrapping_mul(0x9E3779B97F4A7C15) | 1); let secs: u64 = args[2].parse().unwrap();
    let t0 = std::time::Instant::now();
    let (mut pats, mut errs, mut cmp, mut yes, mut bad, mut msg) = (0u64, 0u64, 0u64, 0u64, 0u64, 0u64);
    while t0.elapsed().as_secs() < secs {
        let k = 1 + r.below(6); let p: String = (0..k).map(|_| r.pick(P)).collect(); pats += 1;
        let theirs = globset::Glob::new(&p).and_then(|g| globset::GlobSetBuilder::new().add(g.clone()).build().map(|s| (s, g.compile_matcher())));
        let ours = ci_match::Glob::new(&p);
        let (a, b) = match (theirs, ours) { (Ok(a), Ok(b)) => { let mut set = ci_match::GlobSet::new(); set.add(b.clone()); (a, (set, b)) }
            (Err(a), Err(b)) => { errs += 1; if a.to_string() != b { msg += 1; if msg < 5 { println!("ТЕКСТ {a} | {b}"); } } continue }
            (a, b) => { bad += 1; println!("ГОДНОСТЬ {p:?} {:?} {:?}", a.err().map(|e| e.to_string()), b.err()); continue } };
        for i in 0..12 {
            let t: String = if i < 4 { // путь из самого шаблона
                p.chars().map(|c| match c { '*' => r.pick(T).to_string(), '?' => "x".into(), '{' | '}' if r.chance(70) => "".into(), c => c.to_string() }).collect()
            } else { let k = r.below(7); (0..k).map(|_| r.pick(T)).collect() };
            cmp += 1; let w = a.1.is_match(&t); if w != b.1.is_match(&t) { bad += 1; if bad < 20 { println!("ОДИНОЧНЫЙ {p:?} {t:?} их {w}"); } } cmp += 1; let w = a.0.is_match(&t); yes += w as u64;
            if w != b.0.is_match(&t) { bad += 1; if bad < 20 { println!("ПУТЬ {p:?} {t:?} их {w}"); } }
        }
    }
    println!("glob: шаблонов {pats} (отвергнуты обоими {errs}), сравнений {cmp} (совпало путей {yes}), расхождений {bad}, тексты ошибок разошлись {msg}");
}
