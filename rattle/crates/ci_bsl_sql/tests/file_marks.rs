//! Таблица `file_marks`: признаки содержимого файлов. Строки и описание сняты с оригинала 1.29.0.

mod support;

use ci_base::index::Index;
use ci_base::marks::Marks;
use support::{World, file};

fn world() -> World {
    let texts = [
        (
            "a.py",
            "python",
            "# НЕ РЕДАКТИРОВАТЬ, do not edit\nx=1\n",
            false,
        ),
        ("b.py", "python", "x=\"\u{fffd}\"\n", false),
        ("c.py", "python", "x=1\n", false),
        ("d.md", "text", "<!-- Auto-Generated -->\ntext\n", false),
        ("e.js", "javascript", "\n/* a\n derived FILE */ x\n", false),
        // Файл сверх предела размера: текста в индексе нет, признаки есть.
        ("f.py", "python", "# generated file \u{fffd}\nx=2\n", true),
    ];
    let mut files = Vec::new();
    for (path, language, content, oversize) in texts {
        let mut entry = file(path, &[]);
        entry.language = language.to_string();
        entry.marks = Marks::of(content, language);
        entry.oversize = oversize;
        entry.content = if oversize {
            String::new()
        } else {
            content.to_string()
        };
        files.push(entry);
    }
    World {
        index: Index::build("/tmp".to_string(), files),
        ..World::new()
    }
}

#[test]
fn only_marked_files_have_rows() {
    let world = world();
    assert_eq!(
        world.rows(
            "SELECT f.path, m.lossy, m.derived_line, m.derived_phrase FROM file_marks m \
             JOIN files f ON f.id = m.file_id ORDER BY f.path"
        ),
        "[[\"a.py\",0,1,\"не редактировать\"],[\"b.py\",1,null,null],\
         [\"d.md\",0,1,\"auto-generated\"],[\"e.js\",0,3,\"derived file\"],\
         [\"f.py\",1,1,\"generated file\"]]"
    );
    assert_eq!(world.rows("SELECT count(*) FROM file_marks"), "[[5]]");
    assert_eq!(
        world.rows("SELECT rowid, * FROM file_marks WHERE lossy AND derived_line"),
        "[[6,6,1,1,\"generated file\"]]"
    );
    assert_eq!(
        world.rows("SELECT derived_phrase, count(*) FROM file_marks GROUP BY 1 ORDER BY 1 LIMIT 2"),
        "[[null,1],[\"auto-generated\",1]]"
    );
}

#[test]
fn table_is_described_as_in_the_original() {
    let world = World::new();
    assert_eq!(
        world.rows(
            "SELECT name FROM sqlite_master WHERE rowid > \
             (SELECT rowid FROM sqlite_master WHERE name = 'file_parse_issues') LIMIT 1"
        ),
        "[[\"file_marks\"]]"
    );
    assert_eq!(
        world.rows(
            "SELECT name, type, \"notnull\", dflt_value, pk FROM pragma_table_info('file_marks')"
        ),
        "[[\"file_id\",\"INTEGER\",0,null,1],[\"lossy\",\"INTEGER\",1,\"0\",0],\
         [\"derived_line\",\"INTEGER\",0,null,0],[\"derived_phrase\",\"TEXT\",0,null,0]]"
    );
}
