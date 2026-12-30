//! deep [БАЙТ]: однообразный и глубоко вложенный ввод при стеке 2 МБ (или STACK_KB).
//! Печатает самые медленные случаи и те, где время растёт быстрее длины; паника или переполнение роняют программу.
use std::time::Instant;
fn main() {
    let n: usize = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(100_000);
    let kb: usize = std::env::var("STACK_KB").ok().and_then(|s| s.parse().ok()).unwrap_or(2048);
    let units = ["(", "[", "{", "<", "`${", "a(", "a[", "{a:", "=>", "x=>", "!", "-", "- ", "await ", "typeof ", "new ", "a?", "a?b:", "a?(b):", "a?(b):c=>", "a=", "a,", "a.", "a+", "a**", "a&&", "if(a)", "if(a){}else ", "else ", "for(", "while(a)", "do ", "a:", "function f(){", "function(){", "class A{", "class A extends ", "class A{m(){", "()=>{", "()=>", "async ()=>", "<a>", "<a b={", "<a b=<a ", "</a>", "<a><b>", "/", "/a", "/*", "/**/", "//\n", "\"", "'", "`", "\\", "\\u", "@", "@a(", "#", "#[", "#[a(", "import ", "import{", "export ", "export default ", "type A=", "type A=B<", "A<", "A<B>", "A<(", ":A<", "let a:", "let a:(", "let a:()=>", "let a=(b):", "f(b):c=>", "(a:b)=>", "A|", "|", "&", "keyof ", "infer U extends ", "A extends B?", "A extends B?C:", "declare ", "namespace A{", "enum A{", "switch(a){case b:", "try{", "yield ", "function*g(){yield ", "fn f(){", "fn f(", "fn f<", "impl A{", "impl A for ", "mod a{", "trait T{", "|a|", "||", "&&", "*", "&mut ", "match a{b=>", "match a{", "a!{", "a!(", "macro_rules! a{(", "r#\"", "r#", "'a", "'a:", "loop{", "unsafe{", "let Some(", "use a::{", "use a::", "a::", "a::<", "where A:", "dyn ", "::<", "..", "..=", "return ", "break ", "x as ", "a as b<", "a!", "a!.", "a<b>(", "a<b>", "<!--", "<!-- -->", "<!", "</", "</a", "<div>", "<p>", "<br>", "<li><ul>", "<script>", "<script></script>", "<x-a>", "</x-a>", "<x-a></x-b>", "<a href=\"", "<a b", "<a b=c ", "&", "\n", " ", "\r", ";", "=", "é", "\0", "/** */function f(){}", "function f(){}//a\n", "function f(){}/*a*/", "type A=B/*a*/", "extends ", "0", "0x", "1e", ".", "...", "?.", "a?.(", "<T>", "<T,>(", "<T>(a)=>", "a<b,c>(d)", "[a]=", "({a}={", "({a:", "a ", "unsafe ", "const ", "async ", "pub ", "static ", "extern ", "extern \"C\" ", "default ", "a::b ", "a!", "a! ", "let ", "let a ", "mut ", "ref ", "use ", "use a,", "a as ", "a as b ", "if ", "if a ", "match ", "match a ", "for a in ", "while ", "loop ", "impl ", "impl<", "impl<T>", "fn ", "fn a ", "fn a()", "fn a()->", "struct A{", "struct A(", "struct A<", "enum A{", "union A{", "#![", "|", "|a", "&a", "a..", "a?", "a.b", "a.b()", "a.await", "'a ", "'\\'", "b\"", "/*/*", "*/", "{}", "()", "[]", "{};", "(){}", "a();", "a(b);", "[a,", "(a,", "{a,", "{a:b,", "a?b:c,", "<!--a", "<!--a-->", "<![CDATA[", "<a b=\"c\" ", "<a b='", "<style>", "<x-a>text</x-b>", "<b></a>", "<div></b>", "<p><b></p>", "<table><tr><td>", "class=\"a b\"", "<a class=\"a \">", "var a=", "var a,", "var a=1,", "let{a:", "let[", "a=>{", "async a=>", "async(", "async ", "static ", "get ", "get a(){}", "class ", "class A ", "class A{}", "class A{a=", "class A{a;", "class A{@a ", "class A{static ", "class A{static{", "interface A{", "interface A{a:", "interface A{a():", "type A={a:", "type A=[", "type A=(", "type A=()=>", "type A=new ", "type A=typeof ", "type A=typeof a(", "type A=import(", "let a:A[", "let a:A.", "abstract class A{", "enum A{b=", "for(;;)", "for(a of ", "for(let a=", "case a:", "default:", "return a\n", "a\n", "a\n(b)", "a++\n", "a//b\n", "a/*b*/", "a/b/", "a/b", "=/a/", "=/[", "`${a}`", "`a${b}", "`a", "\"a\"", "\"a\n", "a<b", "a>b", "a>>b", "a>>>=", "a<b>c", "a<(", "a<{", "a<b,", "a<b.", "a<a<", "a<b>()", "f(<T>", "<T,", "<T,>", "<T extends ", "<a>{", "<a>{b}", "<a>text", "<a/>", "<a b/>", "<a.b", "<a:b", "<></>", "<>", "a satisfies ", "a!=", "a!(", "import a from ", "import{a,", "import a,", "export{a,", "export*from ", "export default{a:", "/**a*/", "\u{2028}"];
    let h = std::thread::Builder::new().stack_size(kb << 10).spawn(move || {
        let mut slow: Vec<(u128, String, String)> = Vec::new();
        for (lang, path) in [("rust", "a.rs"), ("javascript", "a.js"), ("typescript", "a.ts"), ("typescript", "a.tsx"), ("html", "a.html")] {
            for u in units {
                for (kind, text) in [("повтор", u.repeat(n / u.len().max(1) + 1)), ("после объявления", format!("const a = {}", u.repeat(n / u.len().max(1) + 1))), ("с хвостом", format!("{}{}", u.repeat(n / u.len().max(1) / 2 + 1), ")}]>;a".repeat(n / 12)))] {
                    eprint!("\r{path} {u:?} {kind}                 ");
                    let t = Instant::now();
                    let r = ci_lang_b::parse(lang, &text, path);
                    let ms = t.elapsed().as_millis();
                    std::hint::black_box(r);
                    // Рост: то же на четверти длины. Линейно — около 4.
                    if ms > 150 {
                        let cut = (text.len() / 4..text.len()).find(|&i| text.is_char_boundary(i)).unwrap();
                        let t = Instant::now(); std::hint::black_box(ci_lang_b::parse(lang, &text[..cut], path));
                        let q = t.elapsed().as_micros().max(1) as f64 / 1000.0;
                        if ms as f64 / q > 8.0 { println!("\nРОСТ x{:.1}: {ms} мс  {path} {u:?} {kind}", ms as f64 / q); }
                    }
                    slow.push((ms, format!("{path} {u:?}"), kind.to_string()));
                }
            }
        }
        slow.sort(); slow.reverse();
        println!("\nслучаев {}, на {n} байт каждый; самые медленные:", slow.len());
        for s in slow.iter().take(12) { println!("{:6} мс  {} ({})", s.0, s.1, s.2); }
    }).unwrap();
    h.join().unwrap();
}
