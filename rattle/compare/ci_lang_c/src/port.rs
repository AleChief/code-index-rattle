//! port ФАЙЛ...: разбор портом, по строке JSON на файл, в том же виде, что у `rattle/oracle`.
//! С `--times` вместо разбора печатает время в микросекундах.
use serde_json::json;
fn main() {
    let mut times = false;
    for path in std::env::args().skip(1) {
        if path == "--times" {
            times = true;
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let source = String::from_utf8_lossy(&bytes).into_owned();
        let ext = path.rsplit('.').next().unwrap_or("").to_lowercase();
        let lang = match ext.as_str() {
            "bsl" | "os" => "bsl",
            "c" => "c",
            "h" | "cpp" | "cxx" | "cc" | "hpp" | "hxx" | "hh" => "cpp",
            "cs" => "csharp",
            "php" | "php5" | "phtml" => "php",
            "rb" => "ruby",
            "swift" => "swift",
            _ => continue,
        };
        let t = std::time::Instant::now();
        let Some(r) = ci_lang_c::parse(lang, &source, &path) else {
            continue;
        };
        if times {
            println!(
                "{:8} us {:9} bytes {}",
                t.elapsed().as_micros(),
                source.len(),
                path
            );
            continue;
        }
        let f: Vec<_> = r.functions.iter().map(|f| json!({"name": f.name, "qualified_name": f.qualified_name, "line_start": f.line_start, "line_end": f.line_end, "args": f.args, "return_type": f.return_type, "docstring": f.docstring, "body": f.body, "is_async": f.is_async, "node_hash": f.node_hash, "override_type": f.override_type, "override_target": f.override_target})).collect();
        let c: Vec<_> = r.classes.iter().map(|c| json!({"name": c.name, "line_start": c.line_start, "line_end": c.line_end, "bases": c.bases, "docstring": c.docstring, "body": c.body, "node_hash": c.node_hash})).collect();
        let i: Vec<_> = r.imports.iter().map(|i| json!({"module": i.module, "name": i.name, "alias": i.alias, "line": i.line, "kind": i.kind})).collect();
        let l: Vec<_> = r
            .calls
            .iter()
            .map(|c| json!({"caller": c.caller, "callee": c.callee, "line": c.line}))
            .collect();
        let v: Vec<_> = r
            .variables
            .iter()
            .map(|v| json!({"name": v.name, "value": v.value, "line": v.line}))
            .collect();
        let inc = r
            .incomplete
            .map(|i| json!({"reason": i.reason, "line": i.line, "missing": i.missing}));
        println!(
            "{}",
            json!({"path": path, "functions": f, "classes": c, "imports": i, "calls": l, "variables": v, "lines_total": r.lines_total, "incomplete": inc})
        );
    }
}
