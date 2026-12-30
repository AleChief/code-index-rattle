// oracle FILE...: печатает по строке JSON на файл — результат разбора оригинальным парсером.
use code_index_core::parser::ParserRegistry;
use serde_json::json;
fn main() {
    let registry = ParserRegistry::new_all();
    for path in std::env::args().skip(1) {
        let Ok(bytes) = std::fs::read(&path) else { continue };
        let source = String::from_utf8_lossy(&bytes).into_owned();
        let ext = path.rsplit('.').next().unwrap_or("").to_lowercase();
        let Some(parser) = registry.get_parser(&ext) else { continue };
        let out = match parser.parse_guarded(&source, &path) {
            Ok(r) => json!({"path": path, "functions": r.functions, "classes": r.classes, "imports": r.imports,
                "calls": r.calls, "variables": r.variables, "lines_total": r.lines_total, "incomplete": r.incomplete}),
            Err(e) => json!({"path": path, "error": e.to_string()}),
        };
        println!("{out}");
    }
}
