// Дифференциальный фаззинг: ci_match::Regex против regex::Regex.
use fuzz::Rng;
use fuzz::gen_re::*;
use std::collections::BTreeMap;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let seed: u64 = args[1].parse().unwrap(); let secs: u64 = args[2].parse().unwrap();
    let mut r = Rng(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1);
    let t0 = std::time::Instant::now();
    let (mut pats, mut ok, mut errs, mut cmp, mut finds, mut bad) = (0u64, 0u64, 0u64, 0u64, 0u64, 0u64);
    let mut msg_bad = 0u64; let mut unsupported = 0u64;
    let mut kinds: BTreeMap<String, u64> = BTreeMap::new();
    while t0.elapsed().as_secs() < secs {
        let mut p = gen_re(&mut r, 3);
        if r.chance(25) { p = mutate(&mut r, p); }
        let (ml, ic) = (r.chance(30), r.chance(20));
        pats += 1;
        let theirs = regex::RegexBuilder::new(&p).multi_line(ml).case_insensitive(ic).build();
        let ours = ci_match::Regex::with_options(&p, ml, ic);
        let (theirs, ours) = match (theirs, ours) {
            (Ok(a), Ok(b)) => (a, b),
            (Err(a), Err(b)) => {
                errs += 1;
                let (a, b) = (a.to_string(), b);
                if a != b {
                    if b.contains("property not found (supp") { unsupported += 1; continue; }
                    msg_bad += 1; if msg_bad < 6 { println!("ТЕКСТ {p:?}\n--- их\n{a}\n--- наш\n{b}"); }
                }
                *kinds.entry(a.lines().last().unwrap().to_string()).or_default() += 1;
                continue;
            }
            (Ok(_), Err(b)) if b.contains("property not found (supp") => { unsupported += 1; continue; }
            (a, b) => { bad += 1; if bad < 20 { println!("ГОДНОСТЬ {p:?} ml={ml} ic={ic}: их {:?} наш {:?}", a.err().map(|e| e.to_string()), b.err()); } continue; }
        };
        ok += 1;
        let mut s = ours.searcher();
        for k in 0..6 {
            let t = gen_text(&mut r, &p, k == 5);
            let want: Vec<(usize, usize)> = theirs.find_iter(&t).map(|m| (m.start(), m.end())).collect();
            for owned in [false, true] {
                let got = collect_ours(&ours, &mut s, &t, owned);
                cmp += 1; finds += want.len() as u64;
                let im = if owned { s.is_match(&t) } else { ours.is_match(&t) };
                if got != want || im != !want.is_empty() {
                    bad += 1;
                    if bad < 20 { println!("ПОИСК {p:?} ml={ml} ic={ic} owned={owned} текст {t:?}\n  их {:?}\n  наш {:?} is_match {im}", &want[..want.len().min(8)], &got[..got.len().min(8)]); }
                }
            }
            let at = r.below(t.len() + 1);
            if t.is_char_boundary(at) {
                cmp += 1;
                let w = theirs.find_at(&t, at).map(|m| (m.start(), m.end())); let g = ours.find_at(&t, at);
                if w != g { bad += 1; if bad < 20 { println!("find_at({at}) {p:?} ml={ml} ic={ic} текст {t:?} их {w:?} наш {g:?}"); } }
            }
        }
    }
    println!("шаблонов {pats}: годных {ok}, отвергнуты обоими {errs}, неподдержанные свойства {unsupported}");
    println!("сравнений поиска {cmp}, совпадений в них {finds}, расхождений {bad}; тексты ошибок разошлись {msg_bad} раз");
    if args.len() > 3 { for (k, v) in kinds { println!("  {v:6} {k}"); } }
}
