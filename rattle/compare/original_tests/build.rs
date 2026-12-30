//! Собирает тесты оригинала, которые запускают готовую программу (`crates/bsl-indexer/tests`), для программы порта.
//! Меняются только имена файлов индекса: Р10 в DECISIONS.md. Базу оригинала тесты читают через `src/lib.rs`: там те же запросы
//! выполняет инструмент `bsl_sql` порта.

use std::path::{Path, PathBuf};
use std::{env, fs};

fn main() {
    println!("cargo::rerun-if-env-changed=PORT");
    let port = env::var("PORT").expect("PORT — полный путь к программе порта");
    println!("cargo::rustc-env=PORT={port}");
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let page = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../crates/code-index-core/src/mcp/page.rs");
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../crates/bsl-indexer/tests");
    println!("cargo::rerun-if-changed={}", folder.display());
    let mut files: Vec<_> = fs::read_dir(&folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    files.sort();
    println!("cargo::rerun-if-changed={}", page.display());
    let text = fs::read_to_string(&page).unwrap();
    let start = text.find("pub const PAGED_TOOLS").unwrap();
    let end = start + text[start..].find("];").unwrap() + 2;
    fs::write(out_dir.join("paged_tools.rs"), &text[start..end]).unwrap();
    let mut out = String::from("use original_tests as code_index_core;\n");
    for file in files {
        if file.extension().is_none_or(|extension| extension != "rs") {
            continue;
        }
        let text = fs::read_to_string(&file)
            .unwrap()
            .replace("//!", "//")
            .replace("use code_index_core::", "use super::code_index_core::")
            .replace("in code_index_core::", "in super::code_index_core::")
            // Тест правит базу оригинала. У порта то же проверяет `metadata_goes_away_with_the_configuration_file`.
            .replace(
                "#[test]\nfn metadata_is_removed_from_a_fully_enriched_index",
                "#[test]\n#[ignore = \"правит базу SQLite\"]\nfn metadata_is_removed_from_a_fully_enriched_index",
            )
            .replace("env!(\"CARGO_BIN_EXE_bsl-indexer\")", "env!(\"PORT\")")
            .replace("\"index.lock", "\"index.rattle.lock")
            .replace("\"index.db\"", "\"index.rattle\"");
        let name = file.file_stem().unwrap().to_str().unwrap();
        out.push_str(&format!("mod {name} {{\n{text}\n}}\n"));
    }
    fs::write(out_dir.join("tests.rs"), out).unwrap();
}
