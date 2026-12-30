//! Тесты `bsl_sql.rs` оригинала. Проверки `tokio` и соединения с SQLite заменены
//! проверкой срока: запросы порта идут в своём потоке и общего состояния не имеют.

mod support;

use ci_bsl_sql::hints::{
    empty_result_hint, searched_proc_tables, sql_limit_value, starts_with_select_or_with,
    string_literals,
};
use ci_json::Json;
use ci_tools::Limits;
use std::time::{Duration, Instant};
use support::{World, texts};

const ENDLESS: &str = "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c) \
                       SELECT count(*) FROM c";

#[test]
fn deadline_holds() {
    let world = World::new();
    let start = Instant::now();
    let args = format!(r#"{{"sql": "{ENDLESS}", "limit": 10}}"#);
    let short = Duration::from_millis(150);
    let answer = world.call_within(args.as_str(), &Limits::standard(), short);
    assert_eq!(
        answer.to_text(),
        r#"{"result":{"error":"query timed out after 150ms and was interrupted","interrupted":true}}"#
    );
    assert!(start.elapsed() < Duration::from_secs(5));
    assert_eq!(world.rows("SELECT 1"), "[[1]]");
}

#[test]
fn whole_seconds_are_written_as_in_the_original() {
    let args = format!(r#"{{"sql": "{ENDLESS}"}}"#);
    let answer =
        World::new().call_within(args.as_str(), &Limits::standard(), Duration::from_secs(1));
    let error = answer
        .get("result")
        .unwrap()
        .get("error")
        .unwrap()
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(error, "query timed out after 1s and was interrupted");
}

#[test]
fn prefix_guard() {
    for sql in [
        "SELECT 1",
        "  select * from x",
        "WITH cte AS (SELECT 1) SELECT * FROM cte",
        "with(1)",
        "-- комментарий\nSELECT 1",
        "/* блок */ SELECT 1",
        "/* a */ -- b\n  WITH cte AS (SELECT 1) SELECT 1",
    ] {
        assert!(starts_with_select_or_with(sql), "{sql}");
    }
    for sql in [
        "DELETE FROM metadata_objects",
        "INSERT INTO x VALUES (1)",
        "PRAGMA table_info(files)",
        "DROP TABLE x",
        "UPDATE x SET y=1",
    ] {
        assert!(!starts_with_select_or_with(sql), "{sql}");
    }
}

#[test]
fn with_delete_is_not_read_only() {
    let error = World::new().error(
        "WITH c AS (SELECT id FROM metadata_objects) DELETE FROM metadata_objects \
         WHERE id IN (SELECT id FROM c)",
    );
    assert_eq!(
        error,
        "statement is not read-only — only SELECT/WITH queries are allowed"
    );
}

#[test]
fn error_suggests_column_and_table() {
    let world = World::new();
    let answer = world.sql("SELECT mm.meta_type FROM metadata_modules mm");
    assert!(texts(answer.get("did_you_mean")).contains(&"module_type".to_string()));
    let hosts = texts(answer.get("column_exists_in_tables"));
    assert!(hosts.contains(&"metadata_objects".to_string()));
    let columns = answer
        .get("query_tables_columns")
        .unwrap()
        .get("metadata_modules");
    assert!(texts(columns).contains(&"module_type".to_string()));

    let answer = world.sql("SELECT * FROM metadata_object");
    assert!(texts(answer.get("did_you_mean")).contains(&"metadata_objects".to_string()));
}

#[test]
fn rows_are_columnar() {
    let answer =
        World::new().sql("SELECT full_name, meta_type FROM metadata_objects ORDER BY full_name");
    assert_eq!(texts(answer.get("columns")), ["full_name", "meta_type"]);
    assert_eq!(answer.get("row_count").unwrap().as_i64(), Some(2));
    assert_eq!(answer.get("truncated").unwrap().as_bool(), Some(false));
    let rows = answer.get("rows").unwrap().as_array().unwrap();
    assert_eq!(rows[0].to_text(), r#"["Catalog.Контрагенты","Catalog"]"#);
}

#[test]
fn limit_sets_truncated() {
    let answer =
        World::new().call(r#"{"sql": "SELECT full_name FROM metadata_objects", "limit": 1}"#);
    assert_eq!(answer.get("row_count").unwrap().as_i64(), Some(1));
    assert_eq!(answer.get("truncated").unwrap().as_bool(), Some(true));
    assert_eq!(answer.get("limit").unwrap().as_i64(), Some(1));
}

#[test]
fn positional_params() {
    let answer = World::new().call(
        r#"{"sql": "SELECT full_name FROM metadata_objects WHERE meta_type = ?1", "params": ["Document"]}"#,
    );
    assert_eq!(
        answer.get("rows").unwrap().to_text(),
        r#"[["Document.Реализация"]]"#
    );
}

#[test]
fn params_are_scalars() {
    let world = World::new();
    let answer =
        world.call(r#"{"sql": "SELECT ?1, ?2, ?3, ?4, ?5", "params": [1, "a", true, null, 3.5]}"#);
    assert_eq!(
        answer.get("rows").unwrap().to_text(),
        r#"[[1,"a",1,null,3.5]]"#
    );
    for params in ["[[1, 2]]", r#"[{"k": 1}]"#] {
        let answer = world.call(&format!(r#"{{"sql": "SELECT ?1", "params": {params}}}"#));
        let error = answer.get("error").unwrap().as_str().unwrap().to_string();
        assert_eq!(
            error,
            "params[0]: only scalars allowed (null/bool/number/string)"
        );
    }
    for params in ["null", "[]"] {
        let answer = world.call(&format!(r#"{{"sql": "SELECT 1", "params": {params}}}"#));
        assert_eq!(answer.get("rows").unwrap().to_text(), "[[1]]");
    }
}

#[test]
fn empty_result_hint_routes_to_search_terms() {
    for sql in [
        "SELECT name FROM functions WHERE name LIKE '%Цены%'",
        "SELECT * FROM proc_call_graph WHERE caller_proc_key='x'",
        "SELECT terms FROM procedure_enrichment WHERE proc_key='y'",
    ] {
        let hint = empty_result_hint(sql);
        assert!(
            hint.contains("search_terms") && hint.contains("триграмм"),
            "{sql}"
        );
    }
    let hint = empty_result_hint("SELECT * FROM data_links WHERE link_kind='owner'");
    assert!(hint.contains("ничего не найдено") && hint.contains("регистр"));
}

#[test]
fn last_limit_of_the_text() {
    assert_eq!(sql_limit_value("SELECT 1 FROM t LIMIT 30"), Some(30));
    assert_eq!(sql_limit_value("select 1 from t limit 30;"), Some(30));
    assert_eq!(
        sql_limit_value("SELECT 1 FROM t LIMIT 10 OFFSET 5"),
        Some(10)
    );
    assert_eq!(
        sql_limit_value("SELECT * FROM (SELECT 1 FROM t LIMIT 100) LIMIT 7"),
        Some(7)
    );
    assert_eq!(sql_limit_value("SELECT 1 FROM t"), None);
    assert_eq!(sql_limit_value("SELECT 1 FROM t LIMIT ?1"), None);
}

#[test]
fn blob_is_replaced_by_its_length() {
    assert_eq!(
        World::new().rows("SELECT x'01020304'"),
        r#"[[{"_blob_bytes":4}]]"#
    );
}

#[test]
fn literals_of_the_text() {
    let sql = "SELECT * FROM functions WHERE name LIKE '%ПоШтрихкоду%'";
    assert_eq!(string_literals(sql), ["%ПоШтрихкоду%"]);
    assert_eq!(
        string_literals("WHERE a = 'один' AND b = 'д''ва'"),
        ["один", "д'ва"]
    );
    assert!(string_literals("SELECT 1 FROM t WHERE id = ?1").is_empty());
}

#[test]
fn queries_about_procedures() {
    assert!(searched_proc_tables(
        "SELECT * FROM functions WHERE name LIKE '%X%'"
    ));
    assert!(searched_proc_tables("select count(*) from PROC_CALL_GRAPH"));
    assert!(searched_proc_tables(
        "SELECT terms FROM procedure_enrichment"
    ));
    assert!(!searched_proc_tables("SELECT * FROM metadata_objects"));
    assert!(!searched_proc_tables("SELECT * FROM data_links"));
}

#[test]
fn terms_fallback_finds_procedures_by_literals() {
    let world = World::new();
    let answer = world.sql("SELECT name FROM functions WHERE name LIKE '%ПоискПоШтрихкодам%'");
    let results = answer
        .get("terms_fallback")
        .unwrap()
        .get("results")
        .unwrap();
    let key = results.as_array().unwrap()[0]
        .get("proc_key")
        .unwrap()
        .as_str()
        .unwrap()
        .to_string();
    assert!(key.contains("НайтиПоШтрихкоду"));
    let answer = world.call(
        r#"{"sql": "SELECT name FROM functions WHERE name LIKE ?1", "params": ["%штрихкод%"]}"#,
    );
    assert!(answer.get("terms_fallback").is_some());
}

#[test]
fn no_terms_fallback_without_words_or_matches() {
    let mut world = World::new();
    let answer = world.sql("SELECT name FROM functions WHERE id = 500");
    assert!(answer.get("terms_fallback").is_none() && answer.get("hint").is_some());
    world.terms.clear();
    let answer = world.sql("SELECT name FROM functions WHERE name LIKE '%Штрихкод%'");
    assert_eq!(answer.get("terms_fallback"), None::<&Json>);
}

fn with_externals() -> World {
    let mut world = World::new();
    for (kind, name) in [
        ("ExternalReport", "Отчет"),
        ("ExternalDataProcessor", "Чистка (epf/1)"),
        ("ExternalDataProcessor", "Чистка (epf/2)"),
    ] {
        world.data.objects.push(support::object(kind, name));
    }
    world
}

/// Прежнее имя внешней обработки сравнивается так, как сказано в запросе; у имени, которое
/// носят две, равенство становится образцом, а список — перечнем обеих.
#[test]
fn former_names_follow_the_comparison() {
    let world = with_externals();
    let start = "SELECT name FROM metadata_objects WHERE full_name";
    let report = r#"[["Отчет"]]"#;
    let both = r#"[["Чистка (epf/1)"],["Чистка (epf/2)"]]"#;
    for (condition, expected) in [
        ("= 'Report.Отчет'", report),
        ("LIKE 'Report.Отчет%'", report),
        ("= 'DataProcessor.Чистка' ORDER BY 1", both),
        ("LIKE 'DataProcessor.Чистка%' ORDER BY 1", both),
        (
            "IN ('Catalog.Нет', 'DataProcessor.Чистка') ORDER BY 1",
            both,
        ),
        (
            "NOT IN ('DataProcessor.Чистка') AND meta_type LIKE 'Ext%'",
            report,
        ),
        (
            "<> 'DataProcessor.Чистка' AND meta_type LIKE 'Ext%'",
            report,
        ),
    ] {
        assert_eq!(
            world.rows(&format!("{start} {condition}")),
            expected,
            "{condition}"
        );
    }
    // Здесь образец не подходит: точные имена названы в ответе.
    let answer = world.sql(&format!("{start} >= 'DataProcessor.Чистка' AND 0"));
    assert_eq!(
        texts(answer.get("did_you_mean")),
        [
            "ExternalDataProcessor.Чистка (epf/1)",
            "ExternalDataProcessor.Чистка (epf/2)"
        ]
    );
    // В таблицах кода имя остаётся как написано, меняется только ключ графа.
    let sql = "SELECT 'Report.Отчет', 'form::Reports.Отчет::Форма::' FROM functions LIMIT 1";
    assert_eq!(
        world.rows(sql),
        r#"[["Report.Отчет","form::ExternalReports.Отчет::Форма::"]]"#
    );
    let args = r#"{"sql":"SELECT name FROM metadata_objects WHERE full_name = ? AND name <> ?2",
        "params":["Report.Отчет","x"]}"#;
    let answer = world.call(args);
    assert_eq!(answer.get("rows").unwrap().to_text(), report);
    assert_eq!(
        answer.get("normalized_literals").unwrap().to_text(),
        r#"[{"from":"Report.Отчет","to":"ExternalReport.Отчет"}]"#
    );
}

/// Страницы вместе дают весь ответ; без сортировки ответ об этом предупреждает.
#[test]
fn pages_give_all_rows() {
    let world = with_externals();
    let whole = world.rows("SELECT name FROM metadata_objects ORDER BY name");
    let mut rows = Vec::new();
    for offset in 0..5 {
        let args = format!(
            r#"{{"sql":"SELECT name FROM metadata_objects ORDER BY name","limit":1,"offset":{offset}}}"#
        );
        let answer = world.call(&args);
        rows.push(answer.get("rows").unwrap().as_array().unwrap()[0].to_text());
        let page = answer.get("page").unwrap();
        assert!(page.get("note").is_none());
        assert_eq!(page.get("has_more"), Some(&Json::Bool(offset < 4)));
    }
    assert_eq!(format!("[{}]", rows.join(",")), whole);
    let loose = world.call(r#"{"sql":"SELECT name FROM metadata_objects","limit":1}"#);
    assert!(loose.get("page").unwrap().get("note").is_some());
}
