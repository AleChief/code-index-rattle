//! Пределы: строки, срок, память, вложенность, запись.

mod common;

use ci_json::Json;
use ci_sql::error::{Res, SqlError};
use ci_sql::plan::TableUse;
use ci_sql::tables::{self, Budget, Column, Table, Texts};
use ci_sql::value::Value;
use ci_sql::{Answer, Query};
use common::{Found, in_thread, run, run_with};
use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

const COUNT: &str = "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c)";

fn one(sql: &str) -> Json {
    run(sql).expect(sql).rows[0][0].clone()
}

fn message(result: Result<Found, SqlError>) -> String {
    match result {
        Err(SqlError::Prepare { message, .. }) => message,
        Err(SqlError::Run(message)) => message,
        other => panic!("ждали ошибку, пришло {other:?}"),
    }
}

#[test]
fn rows_above_the_limit_are_cut() {
    in_thread(|| {
        let forever = format!("{COUNT} SELECT x FROM c");
        for (limit, count, truncated) in [(0, 0, true), (3, 3, true), (40, 40, true)] {
            let found = run_with(&forever, Vec::new(), limit, Duration::from_secs(60)).unwrap();
            assert_eq!((found.rows.len(), found.truncated), (count, truncated));
        }
        let exact = run_with(
            "SELECT id FROM files",
            Vec::new(),
            40,
            Duration::from_secs(60),
        )
        .unwrap();
        assert_eq!((exact.rows.len(), exact.truncated), (40, false));
    });
}

/// Объект JSON с таким числом ключей: `'{"a0":0,…}'`.
fn object(keys: usize) -> String {
    let fields: Vec<String> = (0..keys).map(|at| format!("\"a{at}\":{at}")).collect();
    format!("'{{{}}}'", fields.join(","))
}

/// Время этих запросов растёт с длиной, а не с её квадратом.
#[test]
fn long_queries_are_not_quadratic() {
    in_thread(|| {
        let rows: Vec<String> = (0..100_000).map(|at| format!("({at})")).collect();
        let signs: String = (0..20_000)
            .filter_map(|at| char::from_u32(0x400 + at % 900))
            .collect();
        for (sql, wanted) in [
            (
                format!("SELECT count(*) FROM (VALUES {})", rows.join(",")),
                "[[100000]]",
            ),
            (
                format!("SELECT hex(zeroblob(500000)) GLOB '*[{signs}]*'"),
                "[[0]]",
            ),
        ] {
            let start = Instant::now();
            let found = run_with(&sql, Vec::new(), 500, Duration::from_secs(60)).unwrap();
            let rows = found.rows.into_iter().map(Json::Array).collect();
            assert_eq!(Json::Array(rows).to_text(), wanted);
            let spent = start.elapsed();
            assert!(spent < Duration::from_secs(10), "{spent:?}: {}", &sql[..60]);
        }
    });
}

#[test]
fn endless_queries_stop_at_the_deadline() {
    in_thread(|| {
        let queries = [
            format!("{COUNT} SELECT count(*) FROM c"),
            "SELECT count(*) FROM functions a, functions b, functions c, functions d".to_string(),
            "SELECT count(*) FROM functions a, functions b, functions c, functions d ORDER BY a.id".to_string(),
            format!(
                "SELECT '{}' LIKE '%{}b'",
                "a".repeat(800_000),
                "a".repeat(40_000)
            ),
            "WITH RECURSIVE c(x) AS (SELECT 1 UNION SELECT 1 - x FROM c), d(y) AS (SELECT 1 UNION ALL \
             SELECT y FROM d, c) SELECT count(*) FROM d"
                .to_string(),
            // Долгим бывает и один вызов функции.
            format!("SELECT length(json_patch({0}, {0}))", object(40_000)),
            format!(
                "SELECT length(json_extract({}{}))",
                object(100_000),
                ", '$.a99999'".repeat(900)
            ),
        ];
        for sql in &queries {
            let start = Instant::now();
            let found = run_with(sql, Vec::new(), 500, Duration::from_millis(300));
            assert_eq!(found, Err(SqlError::Timeout), "{sql}");
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "{sql}: {:?}",
                start.elapsed()
            );
        }
    });
}

/// Строки с NULL в списке нельзя перебирать на каждую искомую: их здесь по 90 000.
#[test]
fn incomplete_rows_are_found_by_hash() {
    in_thread(|| {
        let list = "SELECT nullif(0, 0), x.id * 1000 + y.id FROM functions x, functions y";
        let pairs = "SELECT count(*) FROM functions a, functions b WHERE";
        for (sql, count) in [
            (format!("{pairs} (a.id, b.id) IN ({list})"), 0),
            (format!("{pairs} (a.id, b.id) NOT IN ({list})"), 90_000),
            (
                format!("{pairs} (a.id, a.id * 1000 + b.id) IN ({list}) IS NULL"),
                90_000,
            ),
            (
                format!("{pairs} (nullif(a.id, a.id), a.id * 1000 + b.id) IN ({list}) IS NULL"),
                90_000,
            ),
        ] {
            let found = run_with(&sql, Vec::new(), 1, Duration::from_secs(20)).expect(&sql);
            assert_eq!(found.rows[0][0], Json::Int(count), "{sql}");
        }
    });
}

/// Разбор имён и выбор порядка таблиц тоже идут в срок.
#[test]
fn preparation_is_bounded() {
    in_thread(|| {
        let ids = vec!["id"; 2000].join(",");
        let part = format!("SELECT {ids} FROM (SELECT {ids} FROM files LIMIT 1)");
        let joined = |join: fn(usize) -> String| {
            let parts: Vec<String> = (0..60).map(join).collect();
            format!("SELECT count(*) FROM files a {}", parts.join(" "))
        };
        let columns: Vec<String> = (0..1900).map(|at| format!("1 AS c{at}")).collect();
        let wide = format!("WITH w AS (SELECT {} FROM files)", columns.join(","));
        for sql in [
            [part.as_str(); 4].join(" UNION ALL "),
            joined(|at| format!("JOIN files b{at} ON b{at}.id = a.id")),
            joined(|at| format!("JOIN files b{at} ON b{at}.id = a.id + b{}.id", at / 2)),
            joined(|at| format!("NATURAL JOIN files b{at}")),
            format!(
                "{wide} SELECT count(*) FROM w a {}",
                "NATURAL JOIN w ".repeat(50)
            ),
        ] {
            let start = Instant::now();
            let _ = run_with(&sql, Vec::new(), 500, Duration::from_millis(300));
            let spent = start.elapsed();
            assert!(spent < Duration::from_secs(5), "{spent:?}: {}", &sql[..80]);
        }
    });
}

fn run_on<'a>(
    sql: &str,
    time: Duration,
    load: &dyn Fn(&TableUse, &mut Budget) -> Res<Table<'a>>,
) -> Result<Answer<'a>, SqlError> {
    let query = Query {
        sql,
        params: Vec::new(),
        limit: 500,
        deadline: Instant::now().checked_add(time),
    };
    ci_sql::run(query, load)
}

/// Сколько бы частей ни было у запроса, таблица загружается один раз.
#[test]
fn table_is_loaded_once() {
    in_thread(|| {
        let loaded = RefCell::new(Vec::new());
        let load = |used: &TableUse, _: &mut Budget| {
            loaded.borrow_mut().push(tables::name(used.table));
            let columns = vec![Column::Number; used.used.len()];
            Ok(Table { rows: 3, columns })
        };
        let part = "SELECT count(name) FROM functions WHERE id > (SELECT min(id) FROM files)";
        let sql = [part; 100].join(" UNION ALL ");
        let answer = run_on(&sql, Duration::from_secs(20), &load).expect("ответ");
        assert_eq!(answer.rows.len(), 100);
        loaded.borrow_mut().sort();
        assert_eq!(*loaded.borrow(), ["files", "functions"]);
    });
}

#[test]
fn loading_is_bounded() {
    in_thread(|| {
        let heavy = |used: &TableUse, budget: &mut Budget| {
            let mut values = Vec::new();
            for _ in 0..10_000 {
                let value = Value::Str(std::rc::Rc::new("я".repeat(100_000)));
                budget.value(&value)?;
                values.push(value);
                values.truncate(1);
            }
            let columns = vec![Column::Number; used.used.len()];
            Ok(Table { rows: 1, columns })
        };
        let found = run_on(
            "SELECT body FROM functions",
            Duration::from_secs(20),
            &heavy,
        );
        let wanted = "запросу нужно больше 512 МБ памяти под промежуточные строки";
        assert_eq!(found.err(), Some(SqlError::Run(wanted.to_string())));
        let long = |used: &TableUse, budget: &mut Budget| {
            loop {
                budget.value(&Value::Int(1))?;
                if used.used.is_empty() {
                    return Ok(Table::default());
                }
            }
        };
        let found = run_on("SELECT 1 FROM files", Duration::from_millis(100), &long);
        assert_eq!(found.err(), Some(SqlError::Timeout));
    });
}

struct Bodies {
    read: Cell<usize>,
}

impl Texts for Bodies {
    fn value(&self, column: usize, row: usize) -> Value<'static> {
        self.read.set(self.read.get() + 1);
        Value::Str(std::rc::Rc::new(format!("текст {column} {row}")))
    }
}

/// Текст читается только у тех строк, где он понадобился.
#[test]
fn texts_are_read_on_demand() {
    in_thread(|| {
        let bodies = Bodies { read: Cell::new(0) };
        let load = |used: &TableUse, _: &mut Budget| {
            let mut columns = vec![Column::Number; used.used.len()];
            let table = ci_sql::schema::table("functions").expect("functions");
            let body = table.column("body").expect("body");
            columns[body] = Column::Texts(&bodies, 7);
            Ok(Table {
                rows: 100_000,
                columns,
            })
        };
        let sql = "SELECT body FROM functions WHERE id IN (3, 5) ORDER BY id";
        let answer = run_on(sql, Duration::from_secs(20), &load).expect("ответ");
        let texts: Vec<String> = answer
            .rows
            .iter()
            .map(|row| row[0].to_owned_text())
            .collect();
        assert_eq!(texts, ["текст 7 2", "текст 7 4"]);
        assert_eq!(bodies.read.get(), 2);
    });
}

#[test]
fn memory_is_bounded() {
    in_thread(|| {
        let found = run(
            "WITH RECURSIVE c(n, x) AS (SELECT 1, zeroblob(900000) UNION ALL SELECT n + 1, x || '' FROM c \
             WHERE n < 100000) SELECT count(*) FROM (SELECT n, x || n y FROM c ORDER BY y)",
        );
        assert_eq!(
            message(found),
            "запросу нужно больше 512 МБ памяти под промежуточные строки"
        );
        assert_eq!(
            message(run("SELECT zeroblob(2000000000)")),
            "string or blob too big"
        );
        assert_eq!(
            message(run("SELECT length(printf('%.*c', 2000000000, 'x'))")),
            "string or blob too big"
        );
        assert_eq!(
            one("SELECT sum(length(zeroblob(100000))) FROM functions"),
            Json::Int(30_000_000)
        );
    });
}

#[test]
fn nesting_is_bounded() {
    in_thread(|| {
        let deep = |open: &str, close: &str, count: usize| {
            format!("SELECT {}1{}", open.repeat(count), close.repeat(count))
        };
        assert_eq!(one(&deep("(", ")", 900)), Json::Int(1));
        assert_eq!(one(&deep("- ", "", 900)), Json::Int(1));
        assert_eq!(one(&deep("abs(", ")", 90)), Json::Int(1));
        assert_eq!(one(&deep("(SELECT ", ")", 50)), Json::Int(1));
        for (open, close) in [
            ("(", ")"),
            ("- ", ""),
            ("abs(", ")"),
            ("(SELECT ", ")"),
            ("NOT ", ""),
            ("(", ""),
        ] {
            let error = run(&deep(open, close, 100_000)).expect_err(open);
            assert!(
                matches!(error, SqlError::Prepare { .. }),
                "{open}: {error:?}"
            );
        }
        let chain = format!("SELECT 0{}", " + 1".repeat(998));
        assert_eq!(one(&chain), Json::Int(998));
        let long = format!("SELECT 0{}", " + 1".repeat(5000));
        assert_eq!(
            message(run(&long)),
            "Expression tree is too large (maximum depth 1000)"
        );
        let list = format!("SELECT 40000 IN (0{})", ",1".repeat(60_000));
        assert_eq!(one(&list), Json::Int(0));
    });
}

#[test]
fn only_reading_is_possible() {
    in_thread(|| {
        let writes = [
            "INSERT INTO files VALUES (1)",
            "DELETE FROM files",
            "UPDATE files SET path = 1",
            "DROP TABLE files",
            "CREATE TABLE t(x)",
            "PRAGMA user_version = 1",
            "ATTACH 'x.db' AS x",
            "VACUUM INTO 'x.db'",
            "BEGIN",
            "REPLACE INTO files VALUES (1)",
            "SELECT 1; DELETE FROM files",
            "WITH a AS (SELECT 1) DELETE FROM files",
            "SELECT * INTO t FROM files",
            "SELECT * FROM (DELETE FROM files RETURNING id)",
            "SELECT load_extension('x')",
            "SELECT writefile('x', 'y')",
            "SELECT * FROM pragma_journal_mode('wal')",
        ];
        for sql in writes {
            assert!(run(sql).is_err(), "{sql}");
        }
        assert_eq!(
            run("WITH a AS (SELECT 1) DELETE FROM files"),
            Err(SqlError::Write)
        );
        let absent = message(run("SELECT * FROM fts_functions"));
        assert!(
            absent.starts_with("не поддержано в порте: таблица fts_functions"),
            "{absent}"
        );
    });
}

#[test]
fn parameters_are_bound_by_number() {
    in_thread(|| {
        let ask = |sql: &str, params: Vec<Value<'static>>| {
            run_with(sql, params, 10, Duration::from_secs(60)).map(|found| found.rows[0].clone())
        };
        let two = vec![Value::Int(7), Value::Text("я")];
        let both = vec![Json::String("я".to_string()), Json::Int(7)];
        assert_eq!(ask("SELECT ?2, ?1", two.clone()), Ok(both));
        assert_eq!(ask("SELECT ?, ?", two.clone()).unwrap()[0], Json::Int(7));
        let count = ask(
            "SELECT count(*) FROM functions WHERE id < ?1",
            vec![Value::Int(7)],
        );
        assert_eq!(count, Ok(vec![Json::Int(6)]));
        let wrong = ask("SELECT ?1", two).unwrap_err();
        let text = "Wrong number of parameters passed to query. Got 2, needed 1";
        assert_eq!(wrong, SqlError::Run(text.to_string()));
    });
}
