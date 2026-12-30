//! Планировщик не меняет ответ: `CROSS JOIN` в SQLite закрепляет порядок, а поиск
//! по значению отключает `+` перед столбцом.

mod common;

use ci_json::Json;
use common::{in_thread, run, run_with};
use std::time::Duration;

fn sorted(sql: &str) -> Vec<String> {
    let found = run_with(sql, Vec::new(), usize::MAX - 1, Duration::from_secs(120)).expect(sql);
    let mut rows: Vec<String> = found
        .rows
        .into_iter()
        .map(|row| Json::Array(row).to_text())
        .collect();
    rows.sort();
    rows
}

#[test]
fn order_of_tables_does_not_change_the_answer() {
    in_thread(|| {
        let what = "SELECT a.id, b.id, c.name";
        let conditions = [
            "b.file_id = a.id AND c.name = b.name",
            "b.file_id = a.id AND c.file_id = b.file_id AND a.language = 'bsl'",
            "b.file_id = a.id AND (c.id = b.id OR c.id = b.file_id)",
            "b.file_id = a.lines_total AND c.id IN (b.id, a.id, 5)",
            "a.language = 'BSL' COLLATE NOCASE AND b.name = 'f' || a.id AND c.id = b.id + 1",
            "b.id = a.id AND c.name LIKE 'f1%' AND c.file_id BETWEEN a.id AND b.id",
        ];
        for on in conditions {
            let free = sorted(&format!(
                "{what} FROM files a, functions b, functions c WHERE {on}"
            ));
            let fixed = sorted(&format!(
                "{what} FROM files a CROSS JOIN functions b CROSS JOIN functions c WHERE {on}"
            ));
            let back = sorted(&format!(
                "{what} FROM functions c CROSS JOIN functions b CROSS JOIN files a WHERE {on}"
            ));
            assert!(!free.is_empty(), "{on}");
            assert_eq!(free, fixed, "{on}");
            assert_eq!(free, back, "{on}");
        }
    });
}

#[test]
fn outer_joins_keep_unmatched_rows() {
    in_thread(|| {
        let left = "SELECT a.id, b.id FROM files a LEFT JOIN functions b ON b.file_id = a.id + 20";
        let slow = "SELECT a.id, b.id FROM files a LEFT JOIN functions b ON +b.file_id - 20 = a.id";
        let right =
            "SELECT a.id, b.id FROM functions b RIGHT JOIN files a ON b.file_id = a.id + 20";
        assert_eq!(sorted(left), sorted(slow));
        assert_eq!(sorted(left), sorted(right));
        let alone = sorted(&format!("{left} WHERE b.id IS NULL"));
        assert_eq!(alone.len(), 20);
        // Условие, которое отбрасывает строки без пары, делает соединение внутренним.
        for test in [
            "b.id > 0",
            "NOT b.id BETWEEN -5 AND 0",
            "b.name LIKE 'f%'",
            "b.id IN (1, 2, 3)",
        ] {
            let outer = sorted(&format!("{left} WHERE {test}"));
            let inner = left.replace("LEFT JOIN", "JOIN");
            assert_eq!(outer, sorted(&format!("{inner} WHERE {test}")), "{test}");
        }
        for test in [
            "coalesce(b.id, 1) = 1",
            "b.id IS NOT 5",
            "b.id > 0 OR a.id = 21",
            "ifnull(b.name, 'f') LIKE 'f'",
        ] {
            let outer = sorted(&format!("{left} WHERE {test}"));
            assert_eq!(outer, sorted(&format!("{slow} WHERE {test}")), "{test}");
            assert!(outer.iter().any(|row| row.ends_with("null]")), "{test}");
        }
        let full =
            sorted("SELECT a.id, b.id FROM files a FULL JOIN functions b ON b.file_id = a.id + 20");
        let rest = "SELECT NULL, b.id FROM functions b WHERE NOT EXISTS (SELECT 1 FROM files a WHERE b.file_id = a.id + 20)";
        assert_eq!(full, sorted(&format!("{left} UNION ALL {rest}")));
    });
}

#[test]
fn subqueries_agree_with_joins() {
    in_thread(|| {
        let joined = "SELECT a.id, count(b.id) FROM files a LEFT JOIN functions b ON b.file_id = a.id GROUP BY a.id";
        let nested =
            "SELECT a.id, (SELECT count(*) FROM functions b WHERE b.file_id = a.id) FROM files a";
        assert_eq!(sorted(joined), sorted(nested));
        let exists = "SELECT id FROM files a WHERE EXISTS (SELECT 1 FROM functions b WHERE b.file_id = a.id AND b.id > 290)";
        let within =
            "SELECT id FROM files WHERE id IN (SELECT file_id FROM functions WHERE id > 290)";
        let distinct = "SELECT DISTINCT a.id FROM files a JOIN functions b ON b.file_id = a.id WHERE b.id > 290";
        assert_eq!(sorted(exists), sorted(within));
        assert_eq!(sorted(exists), sorted(distinct));
    });
}

/// Столбец-постоянная подзапроса в итоге по пустому набору: NULL, если соединение осталось
/// внешним. В функции, `IS` и `IN (SELECT …)` SQLite, решая это, не заглядывает.
#[test]
fn a_constant_of_an_outer_join_is_lost_as_in_sqlite() {
    in_thread(|| {
        for (condition, wanted) in [
            ("s.c > 7", "[[1,0]]"),
            ("s.c NOT IN (1, 8)", "[[1,0]]"),
            ("s.c + 1 > 8 AND s.c LIKE 'a'", "[[1,0]]"),
            ("s.c LIKE 'a'", "[[null,0]]"),
            ("s.c GLOB '[a-c]*'", "[[null,0]]"),
            ("abs(s.c) > 7", "[[null,0]]"),
            ("s.c IS 7", "[[null,0]]"),
            ("s.c > 7 IS TRUE", "[[null,0]]"),
            ("s.c IN (SELECT 7)", "[[null,0]]"),
            // `NULL NOT IN ()` истинно, поэтому соединение остаётся внешним.
            ("f.id < 0 AND s.c NOT IN ()", "[[null,0]]"),
            ("f.id < 0 AND s.c NOT IN (SELECT 7 WHERE 0)", "[[null,0]]"),
        ] {
            let sql = format!(
                "SELECT s.c, count(f.id) FROM files f LEFT JOIN (SELECT 1 AS c FROM files) s \
                 ON s.c = f.id WHERE {condition}"
            );
            let rows = run(&sql).expect(&sql).rows;
            let rows = rows.into_iter().map(Json::Array).collect();
            assert_eq!(Json::Array(rows).to_text(), wanted, "{condition}");
        }
    });
}

/// Условие отсеивает строки без пары, только если от NULL оно не истинно: `NULL NOT IN ()` истинно,
/// и такое соединение внутренним не становится. Под `CASE` условие о соединении ничего не говорит.
#[test]
fn an_empty_set_keeps_rows_without_a_pair() {
    in_thread(|| {
        for (condition, keeps) in [
            ("s.c NOT IN ()", true),
            ("NOT s.c IN ()", true),
            ("s.c + 1 NOT IN ()", true),
            ("abs(s.c) NOT IN ()", true),
            ("s.c NOT IN (7) OR s.c NOT IN ()", true),
            ("(s.c IN ()) = 0", true),
            ("s.c NOT IN (SELECT 7 WHERE 0)", true),
            ("s.c NOT IN (SELECT id FROM files LIMIT 0)", true),
            ("(s.c, 1) NOT IN (SELECT 7, 1 WHERE 0)", true),
            ("(s.c IN (SELECT 7 WHERE 0)) = 0", true),
            ("s.c NOT IN (7) AND s.c NOT IN ()", false),
            ("s.c NOT IN (7, 8)", false),
            ("s.c NOT IN (NULL, NULL)", false),
            ("s.c NOT IN (7, f.id + 7)", false),
            ("s.c NOT IN (SELECT 7)", false),
        ] {
            for kind in ["LEFT", "FULL"] {
                let from = format!(
                    "SELECT f.id, s.c FROM files f {kind} JOIN (SELECT 1 AS c FROM files) s ON s.c = f.id"
                );
                let found = sorted(&format!("{from} WHERE {condition}"));
                let wrapped = format!("{from} WHERE CASE WHEN {condition} THEN 1 ELSE 0 END");
                assert_eq!(found, sorted(&wrapped), "{kind}: {condition}");
                let lonely = found.iter().any(|row| row.ends_with(",null]"));
                assert_eq!(lonely, keeps, "{kind}: {condition}");
            }
        }
    });
}
