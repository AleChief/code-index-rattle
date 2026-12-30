//! xml ЧИСЛО [СПИСОК_ФАЙЛОВ...]: ci_xml против quick-xml 0.41.
//!
//! ЧИСЛО случайных строк, затем каждый файл из списков (путь на строку) целиком и в
//! трёх испорченных видах. Сверяются события, атрибуты тремя способами, места и
//! тексты ошибок, `read_to_end`.
use ci_xml::{Attribute, Event as E, Reader as R};
use quick_xml::Reader;
use quick_xml::events::{BytesRef, BytesStart, Event};

#[derive(Debug, PartialEq)]
enum Step {
    Ev(E, [Vec<Attribute>; 2], usize),
    Err(String, usize, usize),
}

fn general(r: &BytesRef<'_>) -> String {
    if let Ok(Some(ch)) = r.resolve_char_ref() {
        return ch.to_string();
    }
    let name = r.decode().unwrap_or_default();
    match name.as_ref() {
        "amp" => "&".into(),
        "lt" => "<".into(),
        "gt" => ">".into(),
        "quot" => "\"".into(),
        "apos" => "'".into(),
        o => format!("&{o};"),
    }
}
fn attrs(e: &BytesStart, checks: bool) -> Vec<Attribute> {
    let mut out = vec![];
    for a in e.attributes().with_checks(checks).flatten() {
        let name = String::from_utf8(a.key.as_ref().to_vec()).unwrap();
        match a.normalized_value(quick_xml::XmlVersion::Implicit1_0) {
            Ok(v) => out.push(Attribute {
                name,
                value: v.to_string(),
            }),
            Err(_) => {
                if !checks {
                    out.push(Attribute {
                        name,
                        value: String::new(),
                    })
                }
            }
        }
    }
    out
}
/// Повторы отброшены, значения — как в файле.
fn raw(e: &BytesStart) -> Vec<Attribute> {
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    e.attributes()
        .flatten()
        .map(|a| Attribute {
            name: text(a.key.as_ref()),
            value: text(a.value.as_ref()),
        })
        .collect()
}
fn theirs(s: &str) -> Vec<Step> {
    let mut r = Reader::from_str(s);
    let mut out: Vec<Step> = vec![];
    let mut text: Option<(String, usize)> = None;
    let mut eof = 0;
    loop {
        let ev = r.read_event();
        let pos = r.buffer_position() as usize;
        let push;
        let name = |b: &[u8]| String::from_utf8(b.to_vec()).unwrap();
        match ev {
            Ok(Event::Text(t)) => {
                let d = t.xml10_content().unwrap();
                let u = quick_xml::escape::unescape(&d).unwrap();
                let e = text.get_or_insert((String::new(), 0));
                e.0.push_str(&u);
                e.1 = pos;
                continue;
            }
            Ok(Event::GeneralRef(g)) => {
                let e = text.get_or_insert((String::new(), 0));
                e.0.push_str(&general(&g));
                e.1 = pos;
                continue;
            }
            Ok(Event::Start(e)) => {
                push = Some(Step::Ev(
                    E::Start {
                        name: name(e.name().as_ref()),
                        attributes: attrs(&e, true),
                    },
                    [attrs(&e, false), raw(&e)],
                    pos,
                ))
            }
            Ok(Event::Empty(e)) => {
                push = Some(Step::Ev(
                    E::Empty {
                        name: name(e.name().as_ref()),
                        attributes: attrs(&e, true),
                    },
                    [attrs(&e, false), raw(&e)],
                    pos,
                ))
            }
            Ok(Event::End(e)) => {
                push = Some(Step::Ev(
                    E::End {
                        name: name(e.name().as_ref()),
                    },
                    NONE,
                    pos,
                ))
            }
            Ok(Event::CData(e)) => push = Some(Step::Ev(E::CData(name(&e)), NONE, pos)),
            Ok(Event::Eof) => {
                eof += 1;
                push = Some(Step::Ev(E::Eof, NONE, pos))
            }
            Ok(_) => push = Some(Step::Ev(E::Other, NONE, pos)),
            Err(e) => push = Some(Step::Err(e.to_string(), r.error_position() as usize, pos)),
        }
        if let Some((t, p)) = text.take() {
            out.push(Step::Ev(E::Text(t), NONE, p));
        }
        out.push(push.unwrap());
        if eof == 2 {
            return out;
        }
    }
}
fn mine(s: &str) -> Vec<Step> {
    let mut r = R::new(s);
    let mut out = vec![];
    let mut eof = 0;
    loop {
        match r.next() {
            Ok(e) => {
                let a = match &e {
                    E::Start { .. } | E::Empty { .. } => {
                        [r.attributes_unchecked(), r.attributes_raw()]
                    }
                    _ => NONE,
                };
                if e == E::Eof {
                    eof += 1;
                }
                out.push(Step::Ev(e, a, r.offset()));
            }
            Err(e) => out.push(Step::Err(e.message, e.offset, r.offset())),
        }
        if eof == 2 {
            return out;
        }
    }
}
fn to_end(s: &str) -> (String, String) {
    // read_to_end от каждого первого Start
    let mut r = Reader::from_str(s);
    let a = loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let e = e.to_end().into_owned();
                let n = e.name();
                let x = r.read_to_end(n);
                break match x {
                    Ok(sp) => format!("{:?} {}", (sp.start, sp.end), r.buffer_position()),
                    Err(e) => format!("{} {} {}", e, r.error_position(), r.buffer_position()),
                };
            }
            Ok(Event::Eof) | Err(_) => break String::new(),
            _ => {}
        }
    };
    let mut r = R::new(s);
    let b = loop {
        match r.next() {
            Ok(E::Start { name, .. }) => {
                let x = r.read_to_end(&name);
                break match x {
                    Ok(sp) => format!("{:?} {}", sp, r.offset()),
                    Err(e) => format!("{} {} {}", e.message, e.offset, r.offset()),
                };
            }
            Ok(E::Eof) | Err(_) => break String::new(),
            _ => {}
        }
    };
    (a, b)
}
const NONE: [Vec<Attribute>; 2] = [Vec::new(), Vec::new()];
struct Rng(u64);
impl Rng {
    fn next(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}
fn check(s: &str) -> bool {
    let (a, b) = (theirs(s), mine(s));
    if a != b {
        let i = a.iter().zip(&b).position(|(x, y)| x != y);
        println!(
            "DIFF {:?}\n their {:?}\n mine  {:?}",
            if s.len() < 300 { s } else { "" },
            i.map(|i| &a[i]),
            i.map(|i| &b[i])
        );
        return false;
    }
    let (a, b) = to_end(s);
    if a != b {
        println!("TOEND {:?}\n {a}\n {b}", if s.len() < 300 { s } else { "" });
        return false;
    }
    true
}
fn main() {
    let tokens: Vec<&str> = vec![
        "<",
        ">",
        "/",
        "</",
        "/>",
        "<a>",
        "</a>",
        "<b",
        "</b>",
        "<v8:Type",
        " ",
        "\n",
        "\r\n",
        "\r",
        "\t",
        "=",
        "\"",
        "'",
        "a",
        "b",
        "имя",
        "&",
        ";",
        "&amp;",
        "&lt;",
        "&#38;",
        "&#x26;",
        "&#X26;",
        "&#0;",
        "&#xD800;",
        "&#+5;",
        "&foo;",
        "&#",
        "<!--",
        "-->",
        "--",
        "-",
        "<!",
        "<![CDATA[",
        "]]>",
        "]",
        "[",
        "<!DOCTYPE",
        "<!doctype",
        "<!ENTITY",
        "<!ATTLIST",
        "<!NOTATION",
        "<!ELEMENT",
        "<?",
        "?>",
        "?",
        "<?xml",
        "<?xml version=\"1.0\"?>",
        "\u{FEFF}",
        "a=\"1\"",
        " a='x y'",
        " b=\"&amp;&#10;\"",
        " c=1",
        "#",
        "x",
        "<c d=\"1\" d=\"2 e=\" f='3'/>",
        "😀",
    ];
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut rng = Rng(0x1234567);
    let (mut n, mut bad) = (0u64, 0u64);
    let rounds: usize = args.get(0).map(|x| x.parse().unwrap()).unwrap_or(1000);
    for _ in 0..rounds {
        let k = 1 + rng.next(24);
        let mut s = String::new();
        for _ in 0..k {
            s.push_str(tokens[rng.next(tokens.len())]);
        }
        n += 1;
        if !check(&s) {
            bad += 1;
            if bad > 10 {
                break;
            }
        }
    }
    println!("случайные: {n}, расхождений {bad}");
    let (mut n, mut bad) = (0u64, 0u64);
    for list in args.iter().skip(1) {
        for f in std::fs::read_to_string(list).unwrap().lines() {
            let Ok(s) = std::fs::read_to_string(f) else {
                continue;
            };
            n += 1;
            if !check(&s) {
                bad += 1;
                println!("{f}");
            }
            // порча: вырезать кусок или вставить знак
            for _ in 0..3 {
                let mut a = rng.next(s.len() + 1);
                while !s.is_char_boundary(a) {
                    a -= 1;
                }
                let t = match rng.next(3) {
                    0 => s[..a].to_string(),
                    1 => format!("{}{}{}", &s[..a], tokens[rng.next(tokens.len())], &s[a..]),
                    _ => {
                        let mut b = (a + rng.next(40)).min(s.len());
                        while !s.is_char_boundary(b) {
                            b += 1;
                        }
                        format!("{}{}", &s[..a], &s[b..])
                    }
                };
                n += 1;
                if !check(&t) {
                    bad += 1;
                    println!("{f} (порча)");
                }
            }
        }
    }
    println!("файлы: {n}, расхождений {bad}");
}
