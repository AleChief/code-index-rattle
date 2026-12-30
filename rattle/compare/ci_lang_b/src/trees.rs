//! trees [-t] ФАЙЛ...: `ok` или `ERR`, строка первой ошибки разбора и путь; -t печатает и дерево.
use tree_sitter::{Language, Node, Parser};
fn lang(path: &str) -> Option<Language> {
    Some(match path.rsplit('.').next().unwrap_or("").to_lowercase().as_str() {
        "rs" => tree_sitter_rust::LANGUAGE.into(),
        "js" | "jsx" => tree_sitter_javascript::LANGUAGE.into(),
        "ts" => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        "tsx" => tree_sitter_typescript::LANGUAGE_TSX.into(),
        "html" | "htm" => tree_sitter_html::LANGUAGE.into(),
        _ => return None,
    })
}
fn dump(n: Node, src: &[u8], depth: usize) {
    let t = n.utf8_text(src).unwrap_or("?").replace('\n', "\\n");
    let t: String = t.chars().take(60).collect();
    println!("{}{}{} [{}:{}-{}:{}] {}", "  ".repeat(depth), if n.is_named() { "" } else { "'" }, n.kind(),
        n.start_position().row + 1, n.start_position().column, n.end_position().row + 1, n.end_position().column, t);
    let mut c = n.walk();
    for ch in n.children(&mut c) { dump(ch, src, depth + 1); }
}
fn first_error(n: Node) -> Option<usize> {
    if n.is_error() || n.is_missing() { return Some(n.start_position().row + 1); }
    if !n.has_error() { return None; }
    let mut c = n.walk();
    for ch in n.children(&mut c) { if let Some(l) = first_error(ch) { return Some(l); } }
    None
}
fn main() {
    let mut tree = false;
    for path in std::env::args().skip(1) {
        if path == "-t" { tree = true; continue; }
        let Ok(bytes) = std::fs::read(&path) else { continue };
        let source = String::from_utf8_lossy(&bytes).into_owned();
        let Some(l) = lang(&path) else { continue };
        let mut p = Parser::new();
        p.set_language(&l).unwrap();
        let Some(t) = p.parse(&source, None) else { continue };
        if tree { dump(t.root_node(), source.as_bytes(), 0); }
        println!("{}\t{}\t{}", if t.root_node().has_error() { "ERR" } else { "ok" }, first_error(t.root_node()).unwrap_or(0), path);
    }
}
