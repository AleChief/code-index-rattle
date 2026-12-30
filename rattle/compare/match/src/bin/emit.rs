// Печатает tests/regex_cases.rs: случаи из testdata крейта regex и свои; ожидания даёт настоящий regex.
use fuzz::{Rng, gen_re::*};
use std::fmt::Write;
type Spans = Vec<(usize, usize)>;
fn real(p: &str, ml: bool, ic: bool, t: &str) -> Spans {
    regex::RegexBuilder::new(p).multi_line(ml).case_insensitive(ic).build().unwrap().find_iter(t).map(|m| (m.start(), m.end())).collect()
}
fn row(out: &mut String, p: &str, ml: bool, ic: bool, t: &str, s: &Spans) {
    let mode = match (ml, ic) { (false, false) => "", (true, false) => "m", (false, true) => "i", _ => "mi" };
    writeln!(out, "    ({p:?}, {mode:?}, {t:?}, &{s:?}),").unwrap();
}
fn main() {
    let dir = std::env::args().nth(1).unwrap();
    let mut out = String::new(); let (mut used, mut skipped) = (0, std::collections::BTreeMap::<&str, usize>::new());
    let mut unsupported: Vec<String> = vec![];
    let mut names: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "toml")).collect(); names.sort();
    writeln!(out, "/// Проверки из `testdata` крейта regex 1.13.1 (MIT/Apache-2.0).\nconst TESTDATA: &[Case] = &[").unwrap();
    for f in names {
        let v: toml::Value = std::fs::read_to_string(&f).unwrap().parse().unwrap();
        for t in v["test"].as_array().unwrap() {
            let flag = |k: &str, d: bool| t.get(k).and_then(|x| x.as_bool()).unwrap_or(d);
            let mut skip = |why: &'static str| { *skipped.entry(why).or_default() += 1; };
            let name = format!("{}/{}", f.file_stem().unwrap().to_str().unwrap(), t["name"].as_str().unwrap());
            let Some(p) = t["regex"].as_str() else { skip("набор выражений"); continue };
            if flag("anchored", false) { skip("anchored"); continue }
            if !flag("utf8", true) || !flag("unicode", true) { skip("unicode/utf8 выключены"); continue }
            if t.get("line-terminator").is_some() { skip("другой конец строки"); continue }
            if t.get("match-kind").is_some_and(|x| x.as_str() != Some("leftmost-first")) { skip("другой match-kind"); continue }
            if t.get("search-kind").is_some_and(|x| x.as_str() != Some("leftmost")) { skip("другой search-kind"); continue }
            if t.get("bounds").is_some() || t.get("match-limit").is_some() { skip("bounds/match-limit"); continue }
            if t.get("unescape").is_some() { skip("байты вне UTF-8"); continue }
            let ic = flag("case-insensitive", false); let h = t["haystack"].as_str().unwrap();
            if !flag("compiles", true) { assert!(regex::Regex::new(p).is_err(), "{name}"); assert!(ci_match::Regex::new(p).is_err(), "{name}"); skip("не собирается (проверено)"); continue }
            let want: Spans = t["matches"].as_array().unwrap().iter().map(|m| {
                let m = m.as_table().map(|t| &t["span"]).unwrap_or(m); let a = m.as_array().unwrap();
                let a = if a[0].is_array() { a[0].as_array().unwrap() } else { a };
                (a[0].as_integer().unwrap() as usize, a[1].as_integer().unwrap() as usize) }).collect();
            if regex::RegexBuilder::new(p).case_insensitive(ic).build().is_err() { skip("не для крейта regex"); eprintln!("не собирается {name}"); continue }
            let got = real(p, false, ic, h); if got != want { eprintln!("эталон {name}: в toml {want:?}, крейт {got:?}"); skip("эталон расходится"); continue }
            if ci_match::Regex::new(p).err().is_some_and(|e| e.contains("(supported:")) { skip("свойство не поддержано портом"); unsupported.push(p.to_string()); continue }
            used += 1; writeln!(out, "    // {name}").unwrap(); row(&mut out, p, false, ic, h, &want);
        }
    }
    writeln!(out, "];\n\n/// Шаблоны из `testdata`, которые крейт принимает, а порт отклоняет: свойства не поддержаны.\nconst UNSUPPORTED: &[&str] = &[").unwrap();
    for p in &unsupported { writeln!(out, "    {p:?},").unwrap(); }
    writeln!(out, "];").unwrap(); eprintln!("testdata: взято {used}, пропущено {skipped:?}");
    // свои случаи: код 1С и всё, что нашёл фаззинг
    let mine: &[(&str, bool, bool, &[&str])] = &[
        (r"\W", false, false, &["ß70 "]), (r".\r", false, false, &["中\r", "é\r\n"]), (r"\p{any}Σ", false, false, &["ßΣ", "😀Σσ"]), (r"\W(?is)П", false, false, &["ё п", "😀п"]),
        (r"port:\s*\d+", true, false, &["host: 10.0.0.1\nport: 8080\nname: example\n"]), (r"^port:", true, false, &["host: 10.0.0.1\nport: 8080\nname: example\n"]), (r"8080$", true, false, &["port: 8080\nname: x\n", "port: 8080\r\n"]),
        ("(?i)вызов", false, false, &["\u{1c80}ызов\r\nВЫЗОВ", "вызов\0", "\u{feff}вызов"]), ("(?i)вызов|x", false, false, &["ВыЗоВ X"]),
        (r"^def bar", true, false, &["import os\n\ndef bar():\n    return 1\n"]), (r"^use std::sync::Arc;$", true, false, &["use std::sync::Arc;\r\n\r\nfn bar() {\r\n", "use std::sync::Arc;\n"]), (r"^fn bar\(\) \{$", false, false, &["fn bar() {"]),
        (r"^    return x", true, false, &["def foo(x, y):\n    return x + y"]), (r"^    return x \+ y$", false, false, &["    return x + y"]), (r"(?i)Модуль\.Метод\(", false, false, &["    модуль.метод(Параметр);", "МодульXМетод("]),
        (r"Функция\s+\w+", false, false, &["Функция  Получить_Данные2(А) Экспорт", "функция Х"]), (r"(?i)^\s*(процедура|функция)\s+([а-яё_]\w*)\s*\(", true, false, &["Процедура А()\nКонецПроцедуры\n\n  ФУНКЦИЯ Ёлка (Б) Экспорт\nКонецФункции"]),
        ("значениезаполнено", false, true, &["Если ЗначениеЗаполнено(Ссылка) Тогда"]), (r"\bСсылка\b", false, false, &["Ссылка, СсылкаНа, ТаблицаСсылка.Ссылка"]), (r"(?i)\bконец(если|цикла)\b", false, false, &["КонецЕсли; конеццикла КОНЕЦЕСЛИ_ КонецПопытки"]),
        ("[А-я]+", false, false, &["Ёлка и ёж"]), ("(?i)[а-я]+", false, false, &["Ёлка и ЁЖ"]), (r"\d+", false, false, &["12 ٣٤ ५"]), (r"[[:alpha:]]+", false, false, &["Модуль abc"]), (r"[\w&&[^\d_]]+", false, false, &["Док_12Б"]), (r"[а-я--[аеиоуыэюя]]+", false, false, &["контрагент"]),
        ("a|ab", false, false, &["ab"]), ("ab|a", false, false, &["ab"]), ("(a+?)(b*)", false, false, &["aaabbb"]), ("(?U)a+", false, false, &["aaa"]), ("(?U)a+?", false, false, &["aaa"]), ("a{2,3}?", false, false, &["aaaaa"]), ("(|a)+", false, false, &["aaa"]), ("(a|)+", false, false, &["aaa"]), ("(?:a*)*b", false, false, &["aaab"]), ("(a*)*", false, false, &["aab"]), ("(?x) a  b # хвост\n c", false, false, &["abc"]), (r"(?s).+", false, false, &["а\nб"]), (".+", false, false, &["а\nб\r\nв"]), (r"\Aа|а\z", true, false, &["а\nа\nа"]), ("^", true, false, &["а\nб\n"]), ("$", true, false, &["а\nб\n"]), ("", false, false, &["жа", ""]), (r"\b", false, false, &["да, нет"]), (r"\B", false, false, &["да"]), ("(?i)ss", false, false, &["ſS ß"]), ("(?i)k", false, false, &["\u{212a}k"]), ("(?i)ς", false, false, &["Σσς"]), ("(?i-u)k", false, false, &["\u{212a}K"]), (r"(?mR)^.*$", false, false, &["а\r\nб\rв\n"]), (r"<%[^%]*%>", false, false, &["<% а %> <%%>"]),
        (r"&(НаКлиенте|НаСервере(БезКонтекста)?)", false, false, &["&НаСервереБезКонтекста\n&НаКлиенте"]), (r#""(?:[^"]|"")*""#, false, false, &[r#"А = "один ""два"" три" + "";"#]), (r"(?i)выбрать(\s|.)*?\bиз\b", false, false, &["ВЫБРАТЬ\n  Т.Ссылка КАК Ссылка\nИЗ Документ.Счет КАК Т"]),
    ];
    writeln!(out, "\n/// Код 1С, случаи из тестов оригинала и найденное фаззингом.\nconst OWN: &[Case] = &[").unwrap();
    for (p, ml, ic, texts) in mine { for t in *texts { row(&mut out, p, *ml, *ic, t, &real(p, *ml, *ic, t)); } }
    writeln!(out, "];\n\n/// Случайные шаблоны фаззинга.\nconst RANDOM: &[Case] = &[").unwrap();
    let mut r = Rng(20261223); let mut n = 0;
    while n < 300 {
        let p = gen_re(&mut r, 2); if p.chars().count() > 60 { continue }
        let (ml, ic) = (r.chance(30), r.chance(20));
        let Ok(re) = regex::RegexBuilder::new(&p).multi_line(ml).case_insensitive(ic).build() else { continue };
        let t = gen_text(&mut r, &p, false); let s = real(&p, ml, ic, &t);
        if t.len() < 2 || s.is_empty() && r.chance(80) || s.iter().all(|m| m.0 == m.1) && r.chance(80) || s.len() > 8 { continue }
        let _ = re; n += 1; row(&mut out, &p, ml, ic, &t, &s);
    }
    writeln!(out, "];\n\n/// Отвергнутые шаблоны и текст ошибки.\nconst ERRORS: &[(&str, &str)] = &[").unwrap();
    let mut seen = std::collections::BTreeMap::<String, (String, String)>::new();
    let fixed = ["(", ")", "[", "a[b", "a{2,1}", "a{", "*", "a**(", "(?i", "(?P<a>x)(?P<a>y)", "(?ii)", "(?=а)", "(?<!а)", r"\1", r"\q", r"\p{Foo", r"(а)\2", "[я-а]", "а\nб(", "Модуль.Метод(", "(?P<1>а)", r"\x{110000}", "a{99999999999}", "[[:foo:]", "(?z)а", "+а", "а|*", r"\"];
    let mut add = |p: String| { if let Err(e) = regex::Regex::new(&p) { let e = e.to_string(); let k = e.lines().last().unwrap().to_string(); let short = seen.get(&k).is_none_or(|o| o.0.len() > p.len()); if short { seen.insert(k, (p, e)); } } };
    for _ in 0..200000 { let p = gen_re(&mut r, 1); let p = mutate(&mut r, p); if p.chars().count() < 25 { add(p); } }
    for p in fixed { if let Err(e) = regex::Regex::new(p) { writeln!(out, "    ({p:?}, {:?}),", e.to_string()).unwrap(); } else { eprintln!("годен {p}"); } }
    for (_, (p, e)) in &seen { if e.contains("Unicode property") && ci_match::Regex::new(p).err().is_some_and(|x| x.contains("(supp")) || fixed.contains(&p.as_str()) { continue } writeln!(out, "    ({p:?}, {e:?}),").unwrap(); }
    writeln!(out, "];").unwrap();
    print!("{out}");
}
