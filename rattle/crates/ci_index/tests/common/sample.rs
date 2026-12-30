//! Индекс, в котором заполнено каждое поле.

use ci_base::hash::sha256;
use ci_base::index::{Category, FileEntry, Index};
use ci_base::types::{
    ParseIncomplete, ParseResult, ParsedCall, ParsedClass, ParsedFunction, ParsedImport,
    ParsedVariable,
};
use ci_words::pages::{PageWriter, Pages};

fn some(text: &str) -> Option<String> {
    Some(text.to_string())
}

fn parsed() -> ParseResult {
    ParseResult {
        functions: vec![
            ParsedFunction {
                name: "Тест".to_string(),
                qualified_name: some("Модуль.Тест"),
                line_start: 1,
                line_end: 300,
                args: some("()"),
                return_type: some("i64"),
                docstring: some(""),
                body: "Процедура Тест()\nКонецПроцедуры".to_string(),
                is_async: true,
                node_hash: "ab".to_string(),
                override_type: some("Перед"),
                override_target: some("Запись"),
            },
            ParsedFunction::default(),
        ],
        classes: vec![
            ParsedClass {
                name: "A".to_string(),
                line_start: 3,
                line_end: u32::MAX as usize,
                bases: some("(B)"),
                docstring: some("doc"),
                body: "class A".to_string(),
                node_hash: "cd".to_string(),
            },
            ParsedClass::default(),
        ],
        imports: vec![
            ParsedImport {
                module: some("os"),
                name: some("path"),
                alias: some("p"),
                line: 127,
                kind: "import".to_string(),
            },
            ParsedImport::default(),
        ],
        calls: vec![
            ParsedCall {
                caller: "f".to_string(),
                callee: "g".to_string(),
                line: 128,
            },
            ParsedCall {
                caller: "f".to_string(),
                callee: "h".to_string(),
                line: 16384,
            },
        ],
        variables: vec![
            ParsedVariable {
                name: "x".to_string(),
                value: some("1"),
                line: 9,
            },
            ParsedVariable::default(),
        ],
        lines_total: 5,
        incomplete: Some(ParseIncomplete {
            reason: "timeout".to_string(),
            line: Some(4),
            missing: vec!["f".to_string(), String::new()],
        }),
    }
}

pub fn index() -> Index {
    let code = FileEntry {
        path: "src/Модуль.bsl".to_string(),
        language: "bsl".to_string(),
        category: Category::Code,
        also_text: true,
        content_hash: "00ff".to_string(),
        size: i64::MAX,
        mtime: -5,
        indexed_at: "2026-12-23 22:36:03".to_string(),
        lines_total: 5,
        oversize: true,
        content: "текст \0 \u{10FFFF}".to_string(),
        marks: Default::default(),
        parsed: parsed(),
    };
    let mut incomplete = FileEntry {
        path: "b".to_string(),
        ..FileEntry::default()
    };
    incomplete.parsed.incomplete = Some(ParseIncomplete::default());
    let plain = FileEntry {
        path: "a".to_string(),
        ..FileEntry::default()
    };
    Index::build("/корень".to_string(), vec![plain, incomplete, code])
}

/// Те же данные с испорченными местами, но с верными суммами: дальше порчу ловит только
/// разбор. `spoil` портит данные до оглавления и само оглавление.
pub fn respoil(bytes: &[u8], spoil: &mut dyn FnMut(&mut Vec<u8>)) -> Vec<u8> {
    let pages = Pages::from_memory(bytes.to_vec()).unwrap();
    let mut data = pages.read(0, pages.len() as usize).unwrap();
    let mut head = pages.head().unwrap();
    data.truncate(data.len() - head.len());
    let start = data.len();
    data.append(&mut head);
    spoil(&mut data);
    let start = start.min(data.len());
    let mut writer = PageWriter::to_memory();
    writer.put(&data[..start]).unwrap();
    writer.finish(&data[start..], sha256).unwrap().1
}

/// Кладёт байты в новый файл: запись поверх прежнего ext4 сразу сбрасывает на диск,
/// и десятки тысяч таких записей растягивают тест на минуты.
pub fn put(file: &str, bytes: &[u8]) {
    let _ = std::fs::remove_file(file);
    std::fs::write(file, bytes).unwrap();
}
