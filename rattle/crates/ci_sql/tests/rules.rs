//! Правила SQLite, которые видны только в особых запросах. Ожидания сняты с оригинала.

mod common;

use ci_json::Json;
use common::{describe, in_thread, run};

fn answer(sql: &str) -> String {
    match run(sql) {
        Ok(found) => {
            let rows = found.rows.into_iter().map(Json::Array).collect();
            Json::Array(rows).to_text()
        }
        Err(error) => describe(sql, &error),
    }
}

fn same(cases: &[(&str, &str)]) {
    for (sql, wanted) in cases {
        assert_eq!(answer(sql), *wanted, "{sql}");
    }
}

fn numbers(sql: &str, column: usize) -> Vec<i64> {
    let found = run(sql).expect(sql);
    let cell = |row: &Vec<Json>| row[column].as_i64().expect(sql);
    found.rows.iter().map(cell).collect()
}

/// Столбец результата, порядок и ключ группы с одним выражением — одно значение.
#[test]
fn random_is_computed_once() {
    in_thread(|| {
        for sql in [
            "SELECT random() r FROM functions ORDER BY r",
            "SELECT random() r FROM functions ORDER BY 1",
            "SELECT random() FROM functions ORDER BY random()",
            "SELECT DISTINCT random() r FROM functions ORDER BY r",
            "SELECT random() r FROM functions UNION ALL SELECT random() FROM files ORDER BY random()",
        ] {
            let found = numbers(sql, 0);
            assert!(found.is_sorted(), "{sql}");
            assert!(found.len() >= 300, "{sql}");
        }
        for sql in [
            "SELECT abs(random() % 3) k, count(*) FROM functions GROUP BY 1",
            "SELECT abs(random() % 3) k, count(*) FROM functions GROUP BY k",
            "SELECT abs(random() % 3) k, count(*) FROM functions GROUP BY abs(random() % 3)",
        ] {
            assert_eq!(numbers(sql, 0), [0, 1, 2], "{sql}");
            assert_eq!(numbers(sql, 1).iter().sum::<i64>(), 300, "{sql}");
        }
        same(&[(
            "SELECT a = b FROM (SELECT sum(random() % 100) a, sum(random() % 100) b FROM functions)",
            "[[1]]",
        )]);
        // Другое выражение — другое значение.
        let found = numbers("SELECT random() r FROM functions ORDER BY +r", 0);
        assert!(!found.is_sorted());
    });
}

/// Итог по пустому набору: простой подзапрос вставляется в сам SELECT, и его постоянные
/// столбцы остаются видны. Из остальных подзапросов приходит NULL.
#[test]
fn constants_survive_an_empty_total() {
    in_thread(|| {
        let taken = [
            "FROM (SELECT 'a' k, id FROM files WHERE id < 0) t",
            "FROM (SELECT 'a' k, id FROM files) t WHERE t.id < 0",
            "FROM (SELECT 'a' k, id FROM files) t WHERE 0 LIMIT 5",
            "FROM (SELECT 'a' k, id FROM files ORDER BY id) t WHERE 0 ORDER BY 1",
            "FROM (SELECT 'a' k, id FROM files ORDER BY id) t, functions WHERE 0",
            "FROM functions f JOIN (SELECT 'a' k, id FROM files) t ON t.id = f.id WHERE 0",
            "FROM functions f LEFT JOIN (SELECT 'a' k, id FROM files) t ON t.id = f.id WHERE t.id < 0",
            "FROM (SELECT 'a' k, a.id FROM files a RIGHT JOIN files b ON a.id = b.id) t WHERE 0",
            "FROM (SELECT s.k FROM (SELECT 'a' k FROM files) s) t WHERE 0",
            "FROM (SELECT CASE WHEN id IS NULL THEN 'a' ELSE 'b' END k FROM files) t WHERE 0",
            "FROM (SELECT coalesce(path, 'a') k FROM files) t WHERE 0",
        ];
        for from in taken {
            let sql = format!("SELECT t.k, count(*) {from}");
            assert_eq!(answer(&sql), r#"[["a",0]]"#, "{sql}");
        }
        let apart = [
            "FROM (SELECT 'a' k, id FROM files LIMIT 0) t",
            "FROM (SELECT 'a' k, id FROM files ORDER BY id) t WHERE 0",
            "FROM (SELECT DISTINCT 'a' k FROM files) t WHERE 0",
            "FROM (SELECT 'a' k FROM files GROUP BY id) t WHERE 0",
            "FROM (SELECT 'a' k, max(id) FROM files) t WHERE 0",
            "FROM (SELECT 'a' k, row_number() OVER () FROM files) t WHERE 0",
            "FROM (SELECT 'a' k) t WHERE 0",
            "FROM (SELECT 'a' k FROM files UNION ALL SELECT 'b' FROM files) t WHERE 0",
            "FROM functions f LEFT JOIN (SELECT 'a' k, id FROM files) t ON t.id = f.id WHERE 0",
            "FROM (SELECT 'a' k, id FROM files) t RIGHT JOIN functions f ON t.id = f.id WHERE 0",
            "FROM files f, (SELECT 'a' k FROM files a RIGHT JOIN files b ON a.id = b.id) t WHERE 0",
            "FROM (SELECT s.k FROM (SELECT 'a' k) s) t WHERE 0",
        ];
        for from in apart {
            let sql = format!("SELECT t.k, count(*) {from}");
            assert_eq!(answer(&sql), "[[null,0]]", "{sql}");
        }
        same(&[
            (
                "WITH t AS MATERIALIZED (SELECT 'a' k FROM files) SELECT k, count(*) FROM t WHERE 0",
                "[[null,0]]",
            ),
            (
                "WITH t AS (SELECT 'a' k FROM files) SELECT t.k, u.k, count(*) FROM t, t u WHERE 0",
                r#"[["a","a",0]]"#,
            ),
            (
                "SELECT n, min(k) FROM (SELECT json('[') k, 5 n FROM files WHERE 0)",
                "[[5,null]]",
            ),
            (
                "SELECT k, min(n) FROM (SELECT json('[') k, 5 n FROM files WHERE 0)",
                "SQL execution error: malformed JSON",
            ),
            (
                "SELECT t.k, sum(t.id) FROM (SELECT 'a' k, id FROM files ORDER BY id) t, functions WHERE 0",
                "[[null,null]]",
            ),
            (
                "SELECT t.k, max(t.id) FROM (SELECT 'a' k, id FROM files ORDER BY id) t, functions WHERE 0",
                r#"[["a",null]]"#,
            ),
            (
                "SELECT t.k, count(*) OVER (), count(*) FROM (SELECT 'a' k FROM files) t WHERE 0",
                r#"[["a",1,0]]"#,
            ),
            (
                "SELECT t.k, count(*) FROM (SELECT 'a' k FROM files WHERE 0) t HAVING t.k = 'a'",
                r#"[["a",0]]"#,
            ),
        ]);
    });
}

#[test]
fn join_condition_needs_a_join() {
    in_thread(|| {
        let on = "SQL prepare error: a JOIN clause is required before ON";
        let using = "SQL prepare error: a JOIN clause is required before USING";
        same(&[
            ("SELECT 1 FROM files ON 1", on),
            ("SELECT 1 FROM files ON nosuch", on),
            ("SELECT 1 FROM (files, functions) ON 1", on),
            ("SELECT 1 FROM files, (functions ON 1)", on),
            ("SELECT 1 FROM files ON 1 JOIN functions", on),
            ("SELECT 1 FROM files USING (id)", using),
        ]);
    });
}

#[test]
fn frames_are_checked_while_parsing() {
    in_thread(|| {
        let wrong = "SQL prepare error: unsupported frame specification";
        same(&[
            (
                "WITH a AS (SELECT sum(id) OVER (ROWS BETWEEN 1 FOLLOWING AND CURRENT ROW) FROM files) \
                 SELECT 1",
                wrong,
            ),
            (
                "SELECT sum(nosuch) OVER (ROWS BETWEEN CURRENT ROW AND 1 PRECEDING) FROM nosuch",
                wrong,
            ),
            (
                "SELECT 1 FROM files WINDOW w AS (ROWS BETWEEN CURRENT ROW AND 1 PRECEDING)",
                wrong,
            ),
        ]);
    });
}

/// Столбцы и порядок внутри EXISTS не вычисляются, и лишний агрегат там не ошибка.
#[test]
fn outputs_of_exists_are_not_read() {
    in_thread(|| {
        for inner in [
            "SELECT max(f.id) FROM functions g",
            "SELECT DISTINCT max(f.id) FROM functions g",
            "SELECT max(f.id) FROM functions g ORDER BY 1",
            "SELECT 1 FROM functions g ORDER BY max(f.id)",
            "SELECT max(f.id) UNION SELECT 1",
            "SELECT max(f.id) UNION SELECT 1 LIMIT 1",
            "SELECT max(f.id) UNION ALL SELECT 1 LIMIT 5",
            "SELECT (SELECT max(f.id) FROM functions) FROM functions",
        ] {
            for sql in [
                format!("SELECT count(*) FROM files f WHERE EXISTS ({inner})"),
                format!("SELECT count(*) FROM (SELECT 1 FROM files f WHERE EXISTS ({inner}))"),
            ] {
                assert_eq!(answer(&sql), "[[40]]", "{sql}");
            }
        }
        for (inner, found) in [
            ("SELECT DISTINCT 1 FROM functions LIMIT 5 OFFSET 1", 1),
            ("SELECT 1 UNION SELECT 1 LIMIT 5 OFFSET 1", 0),
            ("SELECT json('[')", 1),
            ("SELECT DISTINCT json('[') FROM functions", 1),
            ("SELECT json('['), count(*) FROM functions", 1),
            ("SELECT 1 FROM functions ORDER BY json('[')", 1),
            ("SELECT json('[') UNION SELECT 1", 1),
            ("SELECT json('[') UNION ALL SELECT 1 ORDER BY 1 LIMIT 5", 1),
        ] {
            let sql = format!("SELECT EXISTS ({inner})");
            assert_eq!(answer(&sql), format!("[[{found}]]"), "{sql}");
        }
        for inner in [
            "SELECT json('[') UNION SELECT 1 LIMIT 2",
            "SELECT json('[') EXCEPT SELECT 1",
            "SELECT max(json('[')) FROM functions",
        ] {
            let sql = format!("SELECT EXISTS ({inner})");
            assert_eq!(answer(&sql), "SQL execution error: malformed JSON", "{sql}");
        }
        for inner in [
            "EXISTS (SELECT max(f.id) UNION SELECT 1 LIMIT 2)",
            "EXISTS (SELECT max(f.id) EXCEPT SELECT 1)",
            "EXISTS (SELECT g.id FROM functions g GROUP BY max(f.id))",
            "EXISTS (SELECT g.id FROM functions g WHERE max(f.id) > 1)",
            "f.id IN (SELECT max(f.id) FROM functions g)",
        ] {
            let sql = format!("SELECT f.id FROM files f WHERE {inner}");
            let found = answer(&sql);
            assert!(
                found.starts_with("SQL prepare error: misuse of aggregate"),
                "{sql}: {found}"
            );
        }
    });
}

#[test]
fn only_plain_numbers_name_columns() {
    in_thread(|| {
        same(&[
            (
                "SELECT likely(1), count(*) FROM files GROUP BY likely(1)",
                "[[1,40]]",
            ),
            (
                "SELECT max(id), count(*) FROM files GROUP BY unlikely(2)",
                "[[40,40]]",
            ),
            (
                "SELECT max(id), count(*) FROM files GROUP BY 0xffffffffffffffff",
                "[[40,40]]",
            ),
            (
                "SELECT 1 FROM files GROUP BY -1",
                "SQL prepare error: 1st GROUP BY term out of range - should be between 1 and 1 in \
                 SELECT 1 FROM files GROUP BY -1 at offset 30",
            ),
        ]);
    });
}

#[test]
fn json_keeps_to_the_original() {
    in_thread(|| {
        same(&[
            ("SELECT json_patch(NULL, 'x')", "[[null]]"),
            (
                "SELECT json_patch('x', NULL)",
                "SQL execution error: malformed JSON",
            ),
            // Порядок подзапроса при соединении отбрасывается, и строки не теряют вид JSON.
            (
                "SELECT json_quote(a.x) FROM (SELECT value x, id FROM json_each('[[1]]') ORDER BY id) a \
                 JOIN json_each('[1]') b",
                r#"[["[1]"]]"#,
            ),
            (
                "SELECT json_quote(a.x) FROM (SELECT value x, id FROM json_each('[[1]]') ORDER BY id) a",
                r#"[["\"[1]\""]]"#,
            ),
        ]);
    });
}

const PAIRS: &str = "(SELECT 1 id, 5 a UNION ALL SELECT 2, 3 UNION ALL SELECT 3, 3 \
                     UNION ALL SELECT 4, 2 UNION ALL SELECT 5, 2 UNION ALL SELECT 6, 5)";

/// Столбцы вне агрегата берутся из строки, где min или max изменился последним. Повтор под
/// DISTINCT агрегата не вычисляет, и решает прошлая строка.
#[test]
fn row_of_the_best_value() {
    in_thread(|| {
        for (call, id) in [
            ("min(a)", 4),
            ("min(DISTINCT a)", 6),
            ("max(DISTINCT a)", 1),
            ("min(DISTINCT nullif(a, a))", 6),
            ("min(a ORDER BY id DESC)", 4),
            (
                "min(a) FILTER (WHERE id = 3), max(a) FILTER (WHERE id = 2)",
                2,
            ),
            ("max(a) FILTER (WHERE id = 2), min(a)", 4),
            ("min(a), max(a) FILTER (WHERE id = 2)", 4),
        ] {
            let sql = format!("SELECT id, {call} FROM {PAIRS}");
            assert_eq!(numbers(&sql, 0), [id], "{sql}");
        }
    });
}

#[test]
fn null_is_a_distinct_value() {
    in_thread(|| {
        let from =
            "FROM (SELECT 'q' a UNION ALL SELECT NULL UNION ALL SELECT NULL UNION ALL SELECT 'q')";
        for (call, wanted) in [
            ("json_group_array(DISTINCT a)", r#""[\"q\",null]""#),
            (
                "json_group_array(DISTINCT a ORDER BY a)",
                r#""[null,\"q\"]""#,
            ),
            ("group_concat(DISTINCT a)", r#""q""#),
            ("count(DISTINCT a)", "1"),
        ] {
            let sql = format!("SELECT {call} {from}");
            assert_eq!(answer(&sql), format!("[[{wanted}]]"), "{sql}");
        }
    });
}

/// При оконных функциях вложенный запрос уже не видит итогов своего SELECT.
#[test]
fn windows_hide_totals_from_subqueries() {
    in_thread(|| {
        for sql in [
            "SELECT sum(id) OVER (), (SELECT min(f.id)) FROM files f",
            "SELECT (SELECT min(f.id) FROM functions), sum(id) OVER () FROM files f GROUP BY language",
            "SELECT sum(id) OVER (), max(id) FROM files f ORDER BY (SELECT min(f.id))",
        ] {
            let found = answer(sql);
            assert!(
                found.starts_with("SQL prepare error: misuse of aggregate: min()"),
                "{sql}: {found}"
            );
        }
        same(&[
            (
                "SELECT sum((SELECT min(f.id))) OVER () FROM files f",
                "[[1]]",
            ),
            (
                "SELECT sum(max(id)) OVER (ORDER BY (SELECT min(f.id))) FROM files f",
                "[[40]]",
            ),
            (
                "SELECT count(*) OVER (), max(id) FROM files f HAVING (SELECT min(f.id)) = 1",
                "[[1,40]]",
            ),
        ]);
    });
}

/// Столбец подзапроса, который никто не читает, не вычисляется — и ошибки в нём нет.
#[test]
fn unread_columns_are_not_computed() {
    in_thread(|| {
        let wrong = "json(id || '[')";
        for from in [
            format!("(SELECT {wrong} x, id FROM files)"),
            format!("(SELECT {wrong} x, id FROM files LIMIT 100)"),
            format!("(SELECT id, {wrong} x FROM files UNION ALL SELECT 1, 2 LIMIT 40)"),
            format!("(SELECT id, {wrong} x FROM files ORDER BY id LIMIT 100)"),
            format!("(SELECT * FROM (SELECT {wrong} x, id FROM files LIMIT 100))"),
            format!("((SELECT {wrong} x, id FROM files LIMIT 100) a JOIN (SELECT 1 one))"),
            format!("files LEFT JOIN (SELECT {wrong} x, id other FROM files) b ON other = id"),
        ] {
            let sql = format!("SELECT count(id) FROM {from}");
            assert_eq!(answer(&sql), "[[40]]", "{sql}");
        }
        for from in [
            format!("(SELECT DISTINCT {wrong} x, id FROM files)"),
            format!("(SELECT {wrong} x, id FROM files GROUP BY id)"),
            format!("(SELECT {wrong} x, id, rank() OVER () FROM files)"),
            format!("(SELECT {wrong} x, id FROM files UNION SELECT 1, 1)"),
            format!("(SELECT {wrong} x, id FROM files ORDER BY x LIMIT 100)"),
            format!("(SELECT {wrong} x, id FROM files) WHERE x IS NOT NULL"),
        ] {
            let sql = format!("SELECT count(id) FROM {from}");
            assert_eq!(answer(&sql), "SQL execution error: malformed JSON", "{sql}");
        }
        let named = format!("WITH c AS (SELECT {wrong} x, id FROM files");
        same(&[
            (&format!("{named}) SELECT count(id) FROM c"), "[[40]]"),
            (
                &format!("{named} ORDER BY id) SELECT id FROM c LIMIT 1"),
                "[[1]]",
            ),
            (
                &format!("{named} LIMIT 100) SELECT count(id) FROM c"),
                "SQL execution error: malformed JSON",
            ),
        ]);
    });
}

#[test]
fn skipped_rows_and_order_are_not_computed() {
    in_thread(|| {
        let wrong = "SQL execution error: malformed JSON";
        same(&[
            ("SELECT json('[') FROM files LIMIT 1 OFFSET 100", "[]"),
            (
                "SELECT json('['), count(*) FROM files LIMIT 1 OFFSET 1",
                "[]",
            ),
            (
                "SELECT json('['), rank() OVER () FROM files LIMIT 1 OFFSET 100",
                "[]",
            ),
            (
                "SELECT json('[') UNION ALL SELECT 5 LIMIT 1 OFFSET 1",
                "[[5]]",
            ),
            ("SELECT id FROM files LIMIT 2 OFFSET 3", "[[4],[5]]"),
            (
                "SELECT count(*) > 0 FROM files HAVING count(*) ORDER BY json('[')",
                "[[1]]",
            ),
            (
                "SELECT DISTINCT json('[') FROM files LIMIT 1 OFFSET 100",
                wrong,
            ),
            (
                "SELECT json('[') FROM files ORDER BY path || 1 LIMIT 1 OFFSET 100",
                wrong,
            ),
        ]);
    });
}

/// Порядок подзапроса пропадает, если у SELECT свой порядок или другие таблицы.
#[test]
fn idle_order_is_dropped() {
    in_thread(|| {
        let inner = "(SELECT id FROM files WHERE id < 4 ORDER BY id DESC)";
        let from = format!("{inner} a");
        for (sql, wanted) in [
            (format!("SELECT id FROM {from}"), "[[3],[2],[1]]"),
            (
                format!("SELECT id FROM {from} ORDER BY 1/0"),
                "[[1],[2],[3]]",
            ),
            (
                format!("SELECT a.id FROM {from}, (SELECT 1) b"),
                "[[1],[2],[3]]",
            ),
            (
                format!("SELECT group_concat(a.id) FROM {from}, (SELECT 1) b"),
                r#"[["3,2,1"]]"#,
            ),
            (
                format!("SELECT a.id, row_number() OVER () FROM {from}, (SELECT 1) b"),
                "[[3,1],[2,2],[1,3]]",
            ),
            (
                format!("WITH s AS MATERIALIZED {inner} SELECT s.id FROM s, (SELECT 1) b"),
                "[[3],[2],[1]]",
            ),
            (
                format!("SELECT c.id FROM (SELECT a.id FROM {from}) c ORDER BY 1/0"),
                "[[1],[2],[3]]",
            ),
            (
                "SELECT a.id FROM (SELECT id FROM files ORDER BY id DESC LIMIT 2) a, (SELECT 1) b"
                    .to_string(),
                "[[40],[39]]",
            ),
        ] {
            assert_eq!(answer(&sql), wanted, "{sql}");
        }
    });
}

#[test]
fn zero_keeps_its_sign() {
    in_thread(|| {
        same(&[
            (
                "SELECT '-0x' * 1.0, '-0' * 1, abs('-0-1')",
                "[[-0.0,0,-0.0]]",
            ),
            ("SELECT 0.0 * -1, abs(-0.5)", "[[-0.0,0.5]]"),
        ]);
    });
}

#[test]
fn rows_are_compared_until_the_first_difference() {
    in_thread(|| {
        let wrong = "SQL execution error: malformed JSON";
        same(&[
            ("SELECT (1, 1) > (NULL, json('['))", "[[null]]"),
            ("SELECT (1, 1) <= (2, json('['))", "[[1]]"),
            ("SELECT (1, 1) <= (1, json('['))", wrong),
            ("SELECT (1, 1) = (NULL, json('['))", wrong),
            (
                "SELECT (2, 1) > (1, 5), (1, 1) > (1, 1), (1, 1) >= (1, 1), (1, 2, 3) < (1, 2, 4)",
                "[[1,0,1,1]]",
            ),
            (
                "SELECT (1, NULL) > (0, 1), (1, NULL) > (1, 1), (NULL, 1) < (1, 1)",
                "[[1,null,null]]",
            ),
        ]);
    });
}

/// Имя типа и правила сравнения — не слово соединения, псевдоним после `AS` им быть может.
#[test]
fn join_words_are_not_types() {
    in_thread(|| {
        for (sql, word) in [
            ("SELECT CAST('1.5' AS LEFT DOUBLE)", "LEFT"),
            ("SELECT CAST('1.5' AS DOUBLE inner)", "inner"),
            ("SELECT CAST('1.5' AS indexed)", "indexed"),
            ("SELECT 'a' = 'A' COLLATE FULL", "FULL"),
        ] {
            let at = sql.find(word).expect(sql);
            let wanted =
                format!("SQL prepare error: near \"{word}\": syntax error in {sql} at offset {at}");
            assert_eq!(answer(sql), wanted);
        }
        same(&[
            ("SELECT CAST('1.5' AS \"LEFT\" DOUBLE)", "[[1.5]]"),
            ("SELECT 1 AS left, 2 AS indexed", "[[1,2]]"),
        ]);
    });
}

/// Несколько строк `VALUES` справа от операции — один операнд, а не первая строка и
/// прибавленные к ответу остальные.
#[test]
fn many_values_are_one_operand() {
    in_thread(|| {
        same(&[
            ("SELECT 1 INTERSECT VALUES ('nan'), (2.0)", "[]"),
            ("SELECT 2 INTERSECT VALUES ('nan'), (2.0)", "[[2]]"),
            ("SELECT 1, 1 EXCEPT VALUES (0, 'a'), (0, 9)", "[[1,1]]"),
            ("SELECT 9 EXCEPT VALUES (0), (9)", "[]"),
            ("SELECT 9 UNION VALUES (3), (3), (9)", "[[3],[9]]"),
            ("SELECT 9 UNION ALL VALUES (3), (3)", "[[9],[3],[3]]"),
            ("VALUES (1), (2), (3) EXCEPT VALUES (2), (3)", "[[1]]"),
            (
                "VALUES (1), (2), (3) EXCEPT VALUES (2), (3) UNION ALL VALUES (7), (7)",
                "[[1],[7],[7]]",
            ),
            (
                "WITH RECURSIVE t(n) AS (VALUES (1), (2) UNION ALL SELECT n + 2 FROM t WHERE n < 4) \
                 SELECT n FROM t",
                "[[1],[2],[3],[4],[5]]",
            ),
            ("SELECT EXISTS(SELECT 1 INTERSECT VALUES (2), (3))", "[[0]]"),
        ]);
    });
}

/// `x IN ()` SQLite заменяет словом `FALSE`, а `IS` с таким словом спрашивает об истинности.
#[test]
fn is_after_an_empty_list_asks_for_truth() {
    in_thread(|| {
        same(&[
            (
                "SELECT 'a' IS (1 IN ()), 5 IS (1 IN ()), 5 IS (1 NOT IN ()), 0 IS NOT (1 IN ())",
                "[[1,0,1,0]]",
            ),
            ("SELECT NULL IS (1 IN ()), 'a' = (1 IN ())", "[[0,0]]"),
        ]);
    });
}
