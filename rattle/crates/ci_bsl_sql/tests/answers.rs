//! Ответ инструмента: аргументы, запреты, подсказки, пределы. Ожидания сняты с оригинала
//! (`compare/ci_sql`), кроме пределов памяти и вложенности: они есть только у порта.

mod support;

use ci_base::index::Index;
use ci_tools::Limits;
use std::time::{Duration, Instant};
use support::{World, file, object};

const ONLY_READ: &str = "only read-only SELECT/WITH queries are allowed (after leading comments)";

#[test]
fn arguments() {
    let world = World::new();
    let error = |args: &str| {
        world
            .call(args)
            .get("error")
            .unwrap()
            .as_str()
            .unwrap()
            .to_string()
    };
    assert_eq!(error("{}"), "missing required parameter 'sql' (string)");
    assert_eq!(
        error(r#"{"sql": 5}"#),
        "missing required parameter 'sql' (string)"
    );
    assert_eq!(
        error(r#"{"sql": "SELECT 1", "params": 5}"#),
        "'params' must be an array of scalars"
    );
    assert_eq!(
        error(r#"{"sql": "SELECT ?1"}"#),
        "SQL execution error: Wrong number of parameters passed to query. Got 0, needed 1"
    );
    assert_eq!(
        error(r#"{"sql": "SELECT ?1, ?2", "params": [1, 2, 3, 4, 5]}"#),
        "SQL execution error: Wrong number of parameters passed to query. Got 3, needed 2"
    );
    for (limit, used) in [
        ("0", 1),
        ("-5", 500),
        ("100000", 5000),
        ("\"7\"", 500),
        ("7", 7),
        ("5.0", 500),
        ("9223372036854775807", 5000),
        ("9223372036854775808", 5000),
        ("18446744073709551615", 5000),
        ("18446744073709551616000", 500),
    ] {
        let answer = world.call(&format!(r#"{{"sql": "SELECT 1", "limit": {limit}}}"#));
        assert_eq!(answer.get("limit").unwrap().as_i64(), Some(used), "{limit}");
    }
}

#[test]
fn nothing_can_be_written() {
    let world = World::new();
    for sql in [
        "INSERT INTO files VALUES (1)",
        "DELETE FROM files",
        "DROP TABLE files",
        "CREATE TABLE x(a)",
        "ATTACH 'x.db' AS x",
        "PRAGMA writable_schema = 1",
        "VACUUM",
        "REPLACE INTO files VALUES (1)",
        "-- SELECT\nDELETE FROM files",
        "/* SELECT */ DROP TABLE files",
        "",
        ";",
    ] {
        assert_eq!(world.error(sql), ONLY_READ, "{sql}");
    }
    for sql in [
        "WITH a AS (SELECT 1) DELETE FROM files",
        "WITH a AS (SELECT 1) UPDATE files SET path = ''",
        "WITH a AS (SELECT 1) INSERT INTO files(path) SELECT * FROM a",
        "WITH a AS (SELECT 1) REPLACE INTO files(path) SELECT 1",
    ] {
        let error = world.error(sql);
        assert_eq!(
            error, "statement is not read-only — only SELECT/WITH queries are allowed",
            "{sql}"
        );
    }
    for sql in ["SELECT 1; DELETE FROM files", "SELECT 1; SELECT 2"] {
        assert_eq!(
            world.error(sql),
            "SQL prepare error: Multiple statements provided",
            "{sql}"
        );
    }
    for sql in [
        "SELECT * FROM (DELETE FROM files)",
        "WITH a AS (DELETE FROM files RETURNING *) SELECT * FROM a",
        "SELECT * INTO x FROM files",
        "SELECT writefile('x', 'y')",
    ] {
        assert!(world.error(sql).starts_with("SQL prepare error: "), "{sql}");
    }
    assert_eq!(world.rows("SELECT count(*) FROM files"), "[[2]]");
}

#[test]
fn russian_types_in_literals_are_translated() {
    let answer = World::new()
        .sql("SELECT full_name FROM metadata_objects WHERE full_name = 'Документ.Реализация'");
    assert_eq!(
        answer.get("rows").unwrap().to_text(),
        r#"[["Document.Реализация"]]"#
    );
    assert_eq!(
        answer.get("normalized_literals").unwrap().to_text(),
        r#"[{"from":"'Документ.Реализация'","to":"'Document.Реализация'"}]"#
    );
    let answer = World::new()
        .call(r#"{"sql": "SELECT 'Документ.Реализация'", "normalize_object_literals": false}"#);
    assert_eq!(
        answer.get("rows").unwrap().to_text(),
        r#"[["Документ.Реализация"]]"#
    );
}

/// Виды без менеджера в коде: `'Роль.Записать'` в запросе по коду бывает вызовом метода
/// переменной, поэтому там переводится только имя, которое есть в конфигурации (#240).
#[test]
fn russian_kinds_without_a_manager_are_translated() {
    let mut world = World::new();
    world.data.objects.push(object("CommonModule", "Общий"));
    world.data.objects.push(object("Role", "Полная"));
    for (sql, expected) in [
        (
            "SELECT full_name FROM metadata_objects WHERE full_name = 'ОбщийМодуль.Общий'",
            r#"[["CommonModule.Общий"]]"#,
        ),
        (
            "SELECT full_name FROM metadata_objects WHERE full_name LIKE 'Роль.%'",
            r#"[["Role.Полная"]]"#,
        ),
        (
            "SELECT 'Роль.Записать' FROM functions LIMIT 1",
            r#"[["Роль.Записать"]]"#,
        ),
        (
            "SELECT 'Роль.Полная' FROM functions LIMIT 1",
            r#"[["Role.Полная"]]"#,
        ),
    ] {
        assert_eq!(world.rows(sql), expected, "{sql}");
    }
    // Значение из `params` сравнивается как передано: так ищут текст из кода.
    let answer = world.call(r#"{"sql": "SELECT ?1", "params": ["ОбщийМодуль.Общий"]}"#);
    assert_eq!(
        answer.get("rows").unwrap().to_text(),
        r#"[["ОбщийМодуль.Общий"]]"#
    );
}

#[test]
fn limit_of_the_text_is_noticed() {
    let answer = World::new().sql("SELECT id FROM files ORDER BY id LIMIT 2");
    let hint = answer.get("hint").unwrap().as_str().unwrap().to_string();
    assert!(
        hint.starts_with("строк ровно LIMIT 2 из текста запроса"),
        "{hint}"
    );
}

#[test]
fn error_place_is_written_as_rusqlite_does() {
    let world = World::new();
    assert_eq!(
        world.error("SELECT 1 FRM files"),
        "SQL prepare error: near \"files\": syntax error in SELECT 1 FRM files at offset 13"
    );
    assert_eq!(
        world.error("SELECT 'a"),
        "SQL prepare error: unrecognized token: \"'a\" in SELECT 'a at offset 7"
    );
}

#[test]
fn long_answer_is_shortened() {
    let mut limits = Limits::standard();
    limits.response_bytes = 2000;
    let sql = "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < 400) \
               SELECT x, 'значение' FROM c";
    let args = format!(r#"{{"sql": "{sql}"}}"#);
    let answer = World::new().call_within(args.as_str(), &limits, Duration::from_secs(8));
    assert_eq!(
        answer.get("response_truncated").unwrap().as_bool(),
        Some(true)
    );
    let result = answer.get("result").unwrap();
    assert_eq!(result.get("rows_total").unwrap().as_i64(), Some(400));
    assert_eq!(result.get("rows").unwrap().as_array().unwrap().len(), 50);
}

#[test]
fn memory_is_limited() {
    let world = World::new();
    let start = Instant::now();
    for sql in [
        "WITH RECURSIVE c(x) AS (SELECT 'ab' UNION ALL SELECT x || x FROM c) SELECT max(length(x)) FROM c",
        "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < 100) \
         SELECT zeroblob(90000000) FROM c",
        "SELECT zeroblob(1e18)",
        "SELECT length(printf('%2000000000s', 'x'))",
    ] {
        let error = world.error(sql);
        let known = [
            "SQL execution error: string or blob too big",
            "SQL execution error: запросу нужно больше 512 МБ памяти под промежуточные строки",
        ];
        assert!(known.contains(&error.as_str()), "{sql}: {error}");
    }
    assert!(start.elapsed() < Duration::from_secs(60));
}

#[test]
fn nesting_is_limited() {
    let world = World::new();
    for (left, right) in [
        ("(", ")"),
        ("- ", ""),
        ("NOT ", ""),
        ("abs(", ")"),
        ("(SELECT ", ")"),
        ("1 IN (", ")"),
        ("CASE WHEN ", " THEN 1 END"),
        ("EXISTS (SELECT ", ")"),
        ("CAST(", " AS INT)"),
        ("", " + 1"),
        ("", " COLLATE NOCASE"),
        ("", " UNION ALL SELECT 1"),
    ] {
        for count in [100_000, 5000] {
            let sql = format!("SELECT {}1{}", left.repeat(count), right.repeat(count));
            assert!(
                world.error(sql.as_str()).starts_with("SQL prepare error: "),
                "{left}1{right}"
            );
        }
        let sql = format!("SELECT {}1{}", left.repeat(50), right.repeat(50));
        assert!(
            world.sql(sql.as_str()).get("rows").is_some(),
            "{left}1{right}"
        );
    }
}

/// Номера записей и файлов без чтения самих записей: файл без функций номеров не сдвигает.
#[test]
fn counted_tables_number_rows_the_same() {
    let files = vec![
        file("a.bsl", &["Найти", "Записать"]),
        file("b.bsl", &[]),
        file("c.bsl", &["Провести"]),
    ];
    let world = World {
        index: Index::build("/tmp".to_string(), files),
        ..World::new()
    };
    let numbers = "SELECT id, file_id FROM functions ORDER BY id DESC";
    assert_eq!(world.rows(numbers), "[[3,3],[2,1],[1,1]]");
    // С именем читаются и записи.
    let named = "SELECT id, file_id, name FROM functions ORDER BY id DESC";
    assert_eq!(
        world.rows(named),
        r#"[[3,3,"Провести"],[2,1,"Записать"],[1,1,"Найти"]]"#
    );
    let grouped = "SELECT f.path, count(*) FROM functions x JOIN files f ON f.id = x.file_id \
                   GROUP BY f.path ORDER BY f.path";
    assert_eq!(world.rows(grouped), r#"[["a.bsl",2],["c.bsl",1]]"#);
    assert_eq!(world.rows("SELECT count(*) FROM functions"), "[[3]]");
    assert_eq!(world.rows("SELECT count(*) FROM calls"), "[[0]]");
}
