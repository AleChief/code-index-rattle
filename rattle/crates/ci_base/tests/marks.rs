//! Признаки текста. Ожидания сняты с таблицы `file_marks` оригинала 1.29.0.

use ci_base::index::{Category, FileEntry, Index};
use ci_base::marks::Marks;

const TEXTS: [(&str, &str, usize, &str); 12] = [
    // Из двух фраз строки берётся первая по списку, а не по месту.
    (
        "python",
        "# DO NOT EDIT, не редактировать\nx=1\n",
        1,
        "не редактировать",
    ),
    (
        "bsl",
        "// Автоизвлечение, не редактировать",
        1,
        "не редактировать",
    ),
    ("bsl", "// автоИЗВЛЕЧЕНИЕ", 1, "автоизвлечение"),
    (
        "text",
        "<!-- Auto-Generated -->\ntext\n",
        1,
        "auto-generated",
    ),
    ("html", "<!-- derived file --><p>", 1, "derived file"),
    (
        "javascript",
        "\n/* a\n derived FILE */ x\n",
        3,
        "derived file",
    ),
    (
        "python",
        "# generated file \u{fffd}\nx=2\n",
        1,
        "generated file",
    ),
    ("php", "# do not edit\n$x = 1;", 1, "do not edit"),
    ("php", "<?php\n// do not edit\n", 0, ""),
    ("python", "x=\"\u{fffd}\"\n", 0, ""),
    ("python", "x=1\n", 0, ""),
    ("text", "", 0, ""),
];

fn entry(at: usize, language: &str, content: &str, oversize: bool) -> FileEntry {
    FileEntry {
        path: format!("{at:02}"),
        language: language.to_string(),
        category: Category::Code,
        content_hash: "00".to_string(),
        oversize,
        content: if oversize {
            String::new()
        } else {
            content.to_string()
        },
        marks: Marks::of(content, language),
        ..FileEntry::default()
    }
}

/// Фраза хранится в индексе, поэтому известна и у файла сверх предела: его текста там нет.
#[test]
fn phrase_is_kept_in_the_index() {
    for oversize in [false, true] {
        let mut files = Vec::new();
        for (language, content, _, _) in TEXTS {
            files.push(entry(files.len(), language, content, oversize));
        }
        let index = Index::build(String::new(), files);
        let mut at = 0;
        for (language, content, line, phrase) in TEXTS {
            let marks = index.files[at].marks;
            let wanted = (line, phrase, content.contains('\u{fffd}'));
            let found = (marks.derived_line, marks.derived_phrase, marks.is_lossy);
            assert_eq!(found, wanted, "{language}: {content}");
            assert_eq!(index.entry(at).unwrap().marks, marks);
            at += 1;
        }
    }
}
