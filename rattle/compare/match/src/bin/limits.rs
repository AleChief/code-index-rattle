// Порог размера: на каком N оригинал и порт перестают принимать шаблон.
fn main() {
    let f: Vec<(&str, fn(usize) -> String)> = vec![
        ("a{1000}{N}", |n| format!("(?:a{{1000}}){{{n}}}")),
        ("ж{1000}{N}", |n| format!("(?:ж{{1000}}){{{n}}}")),
        ("(a{1000}){N}", |n| format!("(a{{1000}}){{{n}}}")),
        ("(a?){N}", |n| format!("(a?){{{n}}}")),
        ("a*{N}", |n| format!("(?:a*){{{n}}}")),
        (r"\w{N}", |n| format!(r"\w{{{n}}}")),
        (r"\W{N}", |n| format!(r"\W{{{n}}}")),
        (r"\d{N}", |n| format!(r"\d{{{n}}}")),
        (r"\s{N}", |n| format!(r"\s{{{n}}}")),
        (r".{N}", |n| format!(r".{{{n}}}")),
        (r"[а-я]{N}", |n| format!(r"[а-я]{{{n}}}")),
        (r"[^а-я]{N}", |n| format!(r"[^а-я]{{{n}}}")),
        (r"(?i)ж{N}", |n| format!(r"(?i)ж{{{n}}}")),
        (r"(?i)a{N}", |n| format!(r"(?i)a{{{n}}}")),
        (r"\pL{N}", |n| format!(r"\pL{{{n}}}")),
        (r"\p{Cyrillic}{N}", |n| format!(r"\p{{Cyrillic}}{{{n}}}")),
        (r"[a-z]{N}", |n| format!(r"[a-z]{{{n}}}")),
        (r"\p{Lu}{N}", |n| format!(r"\p{{Lu}}{{{n}}}")),
    ];
    let ours = |p: &str| ci_match::Regex::new(p).is_ok();
    let theirs = |p: &str| regex::Regex::new(p).is_ok();
    for (name, mk) in f {
        let edge = |ok: &dyn Fn(&str) -> bool| { let (mut lo, mut hi) = (0, 1usize); while hi < 1 << 22 && ok(&mk(hi)) { lo = hi; hi *= 2; } if hi >= 1 << 22 { return usize::MAX; } while hi - lo > (lo / 200).max(1) { let m = (lo + hi) / 2; if ok(&mk(m)) { lo = m } else { hi = m } } lo };
        println!("{name:18} оригинал {:>8} порт {:>8}", edge(&theirs), edge(&ours));
    }
}
