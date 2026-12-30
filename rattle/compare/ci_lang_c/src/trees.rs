//! trees [-a] [-rA-B] ФАЙЛ...: дерево tree-sitter (`-a` — с безымянными узлами, `-r` — строки A..B).
//! trees -e ФАЙЛ...: узлы ERROR и MISSING. trees -q ФАЙЛ...: только пути файлов, где они есть.
use std::fs;
fn lang(ext: &str) -> tree_sitter::Language {
    match ext {
        "bsl" | "os" => tree_sitter_bsl::LANGUAGE.into(),
        "c" => tree_sitter_c::LANGUAGE.into(),
        "h" | "cpp" | "cxx" | "cc" | "hpp" | "hxx" | "hh" => tree_sitter_cpp::LANGUAGE.into(),
        "cs" => tree_sitter_c_sharp::LANGUAGE.into(),
        "php" => tree_sitter_php::LANGUAGE_PHP.into(),
        "rb" => tree_sitter_ruby::LANGUAGE.into(),
        "swift" => tree_sitter_swift::LANGUAGE.into(),
        _ => panic!("ext {ext}"),
    }
}
fn dump(n: tree_sitter::Node, field: Option<&str>, src: &[u8], depth: usize, anon: bool) {
    if n.is_named() || anon || n.is_missing() {
        let t = String::from_utf8_lossy(&src[n.byte_range()]).replace('\n', "\\n");
        let t: String = t.chars().take(70).collect();
        println!(
            "{}{}{}{} [{}:{}-{}:{}] {:?}",
            "  ".repeat(depth),
            field.map(|f| format!("{f}: ")).unwrap_or_default(),
            n.kind(),
            if n.is_missing() { " MISSING" } else { "" },
            n.start_position().row + 1,
            n.start_position().column,
            n.end_position().row + 1,
            n.end_position().column,
            t
        );
    }
    let mut c = n.walk();
    if c.goto_first_child() {
        loop {
            let f = c.field_name();
            dump(c.node(), f, src, depth + 1, anon);
            if !c.goto_next_sibling() {
                break;
            }
        }
    }
}
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let errors = args.iter().any(|a| a == "-e");
    let quiet = args.iter().any(|a| a == "-q");
    let anon = args.iter().any(|a| a == "-a");
    let range = args.iter().find_map(|a| {
        a.strip_prefix("-r").map(|r| {
            r.split_once('-')
                .map(|(a, b)| (a.parse::<usize>().unwrap(), b.parse::<usize>().unwrap()))
                .unwrap()
        })
    });
    for path in args.iter().filter(|a| !a.starts_with('-')) {
        let source = String::from_utf8_lossy(&fs::read(path).unwrap()).into_owned();
        let ext = path.rsplit('.').next().unwrap().to_lowercase();
        let source = if ext == "swift" {
            source.replace("\r\n", "\n")
        } else {
            source
        };
        let mut p = tree_sitter::Parser::new();
        p.set_language(&lang(&ext)).unwrap();
        let tree = if ext == "bsl" || ext == "os" {
            let s = bsl_parse::strip_extension_directives(&source);
            bsl_parse::parse_with_normalization(&mut p, &s).unwrap()
        } else {
            p.parse(&source, None).unwrap()
        };
        let root = tree.root_node();
        if quiet {
            if root.has_error() {
                println!("{path}");
            }
        } else if errors {
            if root.has_error() {
                let mut stack = vec![root];
                while let Some(n) = stack.pop() {
                    if n.is_error() || n.is_missing() {
                        let t = String::from_utf8_lossy(&source.as_bytes()[n.byte_range()])
                            .replace('\n', "\\n");
                        println!(
                            "{path}:{} {} parent={} {:?}",
                            n.start_position().row + 1,
                            if n.is_missing() {
                                format!("MISSING {}", n.kind())
                            } else {
                                "ERROR".into()
                            },
                            n.parent().map(|p| p.kind()).unwrap_or(""),
                            t.chars().take(160).collect::<String>()
                        );
                        continue;
                    }
                    if !n.has_error() {
                        continue;
                    }
                    let mut c = n.walk();
                    let ch: Vec<_> = n.children(&mut c).collect();
                    stack.extend(ch.into_iter().rev());
                }
            }
        } else if let Some((a, b)) = range {
            let mut c = root.walk();
            for ch in root.children(&mut c) {
                if ch.end_position().row + 1 >= a && ch.start_position().row + 1 <= b {
                    dump(ch, None, source.as_bytes(), 0, anon);
                }
            }
        } else {
            dump(root, None, source.as_bytes(), 0, anon);
        }
    }
}
