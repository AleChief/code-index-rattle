//! Отсев повторной выдачи. Случаи — из тестов `serve_dedup.rs` оригинала; порт работает с
//! разобранным ответом, а не с его текстом, поэтому двойной формы ответа здесь нет.

#[path = "../src/dedup.rs"]
#[allow(dead_code)]
mod dedup;
#[path = "../src/fields.rs"]
#[allow(dead_code)]
mod fields;

use ci_json::Json;
use dedup::{Dedup, Delivery, Limits, STANDARD, prints_of};
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

const SCOPE: &str = "get_callers|ut";
const S1: Option<&str> = Some("s1");

fn json(text: &str) -> Json {
    Json::parse(text).unwrap()
}

fn table(rows: &str) -> Json {
    json(format!(r#"{{"result":{{"rows":{rows}}}}}"#).as_str())
}

fn bare(rows: &str) -> Json {
    json(format!(r#"{{"result":{rows}}}"#).as_str())
}

/// Ответ после отсева и число опущенных строк.
fn process(dedup: &Dedup, session: Option<&str>, scope: &str, payload: &Json) -> (Json, usize) {
    let mut payload = payload.clone();
    let elided = dedup.process(session, scope, &mut payload);
    (payload, elided)
}

/// Одна часть ответа, который ещё не отдан.
fn part(delivery: &mut Delivery, scope: &str, payload: &mut Json) -> usize {
    let prints = prints_of(scope, payload);
    delivery.process(scope, prints.as_slice(), payload)
}

fn rows(payload: &Json) -> String {
    let result = payload.get("result").unwrap();
    result.get("rows").unwrap_or(result).to_text()
}

fn names(scopes: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    for scope in scopes {
        out.push(scope.to_string());
    }
    out
}

fn limited(rows_per_session: usize, sessions: usize, rows: usize) -> Dedup {
    Dedup::new(
        true,
        Limits {
            rows_per_session,
            sessions,
            rows,
        },
    )
}

#[test]
fn only_the_scopes_that_were_delivered_are_remembered() {
    for is_table in [false, true] {
        let dedup = Dedup::new(true, STANDARD);
        let make = |rows: &str| if is_table { table(rows) } else { bare(rows) };
        let (old, mixed) = (make(r#"["old"]"#), make(r#"["old","new"]"#));
        process(&dedup, S1, "tool|alpha", &old);
        process(&dedup, S1, "tool|beta", &old);
        {
            let mut delivery = dedup.begin(S1);
            assert_eq!(part(&mut delivery, "tool|alpha", &mut mixed.clone()), 1);
            assert_eq!(part(&mut delivery, "tool|beta", &mut mixed.clone()), 1);
        }
        assert_eq!(dedup.stats(), (1, 0), "брошенная выдача ничего не меняет");
        let mut delivery = dedup.begin(S1);
        part(&mut delivery, "tool|alpha", &mut mixed.clone());
        part(&mut delivery, "tool|beta", &mut mixed.clone());
        delivery.commit(&names(&["tool|alpha"]));
        assert_eq!(dedup.stats(), (1, 1));

        let (alpha, elided) = process(&dedup, S1, "tool|alpha", &mixed);
        assert_eq!((elided, rows(&alpha).as_str()), (2, "[]"));
        let (beta, elided) = process(&dedup, S1, "tool|beta", &mixed);
        assert_eq!((elided, rows(&beta).as_str()), (1, r#"["new"]"#));
        for (payload, count) in [(alpha, 2), (beta, 1)] {
            let owner = if is_table {
                payload.get("result").unwrap()
            } else {
                &payload
            };
            let mark = owner.get("rows_elided_already_delivered").unwrap();
            assert_eq!(mark.as_i64(), Some(count));
        }
    }
}

#[test]
fn a_delivery_without_a_session_or_with_dedup_off_changes_nothing() {
    for (is_enabled, session) in [(true, None), (false, S1)] {
        let dedup = Dedup::new(is_enabled, STANDARD);
        let payload = bare(r#"["new"]"#);
        let mut delivery = dedup.begin(session);
        for _ in 0..2 {
            let mut copy = payload.clone();
            assert_eq!(part(&mut delivery, SCOPE, &mut copy), 0);
            assert_eq!(copy, payload);
        }
        delivery.commit(&names(&[SCOPE]));
        assert_eq!(dedup.stats(), (0, 0));
        assert_eq!(process(&dedup, session, SCOPE, &payload), (payload, 0));
    }
}

#[test]
fn history_and_undelivered_rows_share_one_limit() {
    let dedup = limited(2, 2_000, 2_000_000);
    process(&dedup, S1, SCOPE, &table(r#"["old"]"#));
    let mixed = table(r#"["old","new","new","overflow"]"#);
    {
        let mut delivery = dedup.begin(S1);
        let mut first = mixed.clone();
        assert_eq!(part(&mut delivery, SCOPE, &mut first), 1);
        assert_eq!(rows(&first), r#"["new","new","overflow"]"#);
        let mut second = mixed.clone();
        assert_eq!(part(&mut delivery, SCOPE, &mut second), 3);
        assert_eq!(rows(&second), r#"["overflow"]"#);
    }
    assert_eq!(process(&dedup, S1, SCOPE, &mixed).1, 1);
    assert_eq!(process(&dedup, S1, SCOPE, &mixed).1, 3);
}

#[test]
fn memory_limits_apply_only_when_a_delivery_is_committed() {
    let dedup = limited(2, 1, 2_000_000);
    let payload = table(r#"["A","B","C"]"#);
    process(&dedup, Some("old"), SCOPE, &payload);
    for is_committed in [false, true] {
        let mut delivery = dedup.begin(Some("new"));
        part(&mut delivery, SCOPE, &mut payload.clone());
        if is_committed {
            delivery.commit(&[]);
        } else {
            drop(delivery);
        }
        assert_eq!(dedup.stats(), (1, 0));
    }
    let mut delivery = dedup.begin(Some("new"));
    part(&mut delivery, SCOPE, &mut payload.clone());
    delivery.commit(&names(&[SCOPE]));
    assert_eq!(dedup.stats(), (1, 0), "сессия old вытеснена");
    let (out, elided) = process(&dedup, Some("new"), SCOPE, &payload);
    assert_eq!((elided, rows(&out).as_str()), (2, r#"["C"]"#));
    assert_eq!(process(&dedup, Some("old"), SCOPE, &payload).1, 0);
}

#[test]
fn recent_sessions_survive_when_memory_runs_out() {
    let dedup = limited(50_000, 2, 3);
    let one = table(r#"["a"]"#);
    for session in ["old", "new"] {
        assert_eq!(process(&dedup, Some(session), SCOPE, &one).1, 0);
    }
    assert_eq!(process(&dedup, Some("old"), SCOPE, &one).1, 1);
    process(&dedup, Some("third"), SCOPE, &one);
    assert_eq!(dedup.stats().0, 2);
    // Вытеснена `new`: `old` спрашивали позже.
    assert_eq!(process(&dedup, Some("old"), SCOPE, &one).1, 1);
    process(&dedup, Some("third"), SCOPE, &table(r#"["b","c"]"#));
    assert_eq!(
        dedup.stats().0,
        1,
        "три строки третьей сессии заняли всё место"
    );
    assert_eq!(process(&dedup, Some("third"), SCOPE, &one).1, 1);
    dedup.forget("third");
    assert_eq!(dedup.stats().0, 0);
}

#[test]
fn a_second_delivery_waits_for_the_first() {
    for is_committed in [false, true] {
        let dedup = Arc::new(Dedup::new(true, STANDARD));
        let mut delivery = dedup.begin(S1);
        part(&mut delivery, "tool|alpha", &mut table(r#"["A"]"#));
        part(&mut delivery, "tool|beta", &mut table(r#"["B"]"#));
        let (sender, receiver) = mpsc::channel();
        let other = dedup.clone();
        let worker = std::thread::spawn(move || {
            let mut delivery = other.begin(S1);
            let mut alpha = table(r#"["A","C"]"#);
            let mut beta = table(r#"["B"]"#);
            let counts = (
                part(&mut delivery, "tool|alpha", &mut alpha),
                part(&mut delivery, "tool|beta", &mut beta),
            );
            delivery.commit(&names(&["tool|alpha", "tool|beta"]));
            sender.send((alpha, beta, counts)).unwrap();
        });
        assert!(receiver.recv_timeout(Duration::from_millis(100)).is_err());
        if is_committed {
            delivery.commit(&names(&["tool|alpha"]));
        } else {
            drop(delivery);
        }
        let (alpha, beta, counts) = receiver.recv().unwrap();
        worker.join().unwrap();
        assert_eq!(counts, (usize::from(is_committed), 0));
        let expected = if is_committed {
            r#"["C"]"#
        } else {
            r#"["A","C"]"#
        };
        assert_eq!(rows(&alpha), expected);
        assert_eq!(rows(&beta), r#"["B"]"#);
        let again = table(r#"["A","C"]"#);
        assert_eq!(process(&dedup, S1, "tool|alpha", &again).1, 2);
        assert_eq!(process(&dedup, S1, "tool|beta", &beta).1, 1);
    }
}

#[test]
fn the_first_delivery_keeps_all_rows() {
    let dedup = Dedup::new(true, STANDARD);
    let payload = table(r#"[["A",1],["B",2]]"#);
    assert_eq!(process(&dedup, S1, SCOPE, &payload), (payload, 0));
}

#[test]
fn copies_within_one_delivery_remain() {
    let dedup = Dedup::new(true, STANDARD);
    let copies = r#"[["A",1],["A",1],["B",2]]"#;
    let with_count = format!(r#"{{"result":{{"rows":{copies},"row_count":3}}}}"#);
    for (scope, payload) in [("a", bare(copies)), ("b", json(&with_count))] {
        let (first, elided) = process(&dedup, S1, scope, &payload);
        assert_eq!((first, elided), (payload.clone(), 0));
        assert_eq!(process(&dedup, S1, scope, &payload).1, 3);
    }
}

#[test]
fn the_second_delivery_drops_repeats_and_says_so() {
    let dedup = Dedup::new(true, STANDARD);
    process(&dedup, S1, SCOPE, &table(r#"[["A",1],["B",2]]"#));
    let (out, elided) = process(&dedup, S1, SCOPE, &table(r#"[["A",1],["B",2],["C",3]]"#));
    assert_eq!((elided, rows(&out).as_str()), (2, r#"[["C",3]]"#));
    let result = out.get("result").unwrap();
    let mark = result.get("rows_elided_already_delivered").unwrap();
    assert_eq!(mark.as_i64(), Some(2));
}

#[test]
fn the_order_of_keys_does_not_make_a_row_new() {
    let dedup = Dedup::new(true, STANDARD);
    process(&dedup, S1, SCOPE, &bare(r#"[{"a":1,"b":{"c":2,"d":3}}]"#));
    let (_, elided) = process(&dedup, S1, SCOPE, &bare(r#"[{"b":{"d":3,"c":2},"a":1}]"#));
    assert_eq!(elided, 1);
}

#[test]
fn sessions_repositories_and_tools_do_not_mix() {
    let dedup = Dedup::new(true, STANDARD);
    let payload = table(r#"[["AccumulationRegister.ent_Инвентарь"]]"#);
    process(&dedup, S1, "bsl_sql|ut-test", &payload);
    for (session, scope) in [
        (Some("s2"), "bsl_sql|ut-test"),
        (S1, "bsl_sql|ut"),
        (S1, "search_text|ut-test"),
    ] {
        assert_eq!(process(&dedup, session, scope, &payload).1, 0, "{scope}");
    }
    assert_eq!(process(&dedup, S1, "bsl_sql|ut", &payload).1, 1);
}

#[test]
fn an_answer_without_a_list_is_not_touched() {
    let dedup = Dedup::new(true, STANDARD);
    for text in [
        r#"{"result":{"functions":[{"name":"X"}]}}"#,
        r#"{"result":{"rows":5}}"#,
        r#"{"result":"текст"}"#,
        r#"{"status":"indexing"}"#,
        // Пустой список — не следствие отсева: «данных нет» должно остаться без пометки.
        r#"{"hint":"0 вызывателей","result":[]}"#,
    ] {
        let payload = json(text);
        for _ in 0..2 {
            assert_eq!(process(&dedup, S1, SCOPE, &payload), (payload.clone(), 0));
        }
    }
}

#[test]
fn a_bare_list_is_marked_next_to_the_result() {
    let dedup = Dedup::new(true, STANDARD);
    let payload = bare(r#"[{"caller":"A"},{"caller":"B"}]"#);
    process(&dedup, S1, SCOPE, &payload);
    let (out, elided) = process(&dedup, S1, SCOPE, &payload);
    assert_eq!((elided, rows(&out).as_str()), (2, "[]"));
    let mark = out.get("rows_elided_already_delivered").unwrap();
    assert_eq!(mark.as_i64(), Some(2));
    let hint = out.get("hint").unwrap().as_str().unwrap();
    assert!(hint.contains("does NOT mean"));
}

#[test]
fn a_hint_that_was_there_is_kept() {
    let dedup = Dedup::new(true, STANDARD);
    let payload = json(r#"{"hint":"truncated","result":[{"caller":"A"}],"truncated":true}"#);
    process(&dedup, S1, SCOPE, &payload);
    let (out, _) = process(&dedup, S1, SCOPE, &payload);
    let expected =
        r#"{"hint":"truncated","result":[],"rows_elided_already_delivered":1,"truncated":true}"#;
    assert_eq!(out.to_text(), expected);
}

#[test]
fn a_reset_returns_the_rows_again() {
    let dedup = Dedup::new(true, STANDARD);
    let payload = bare(r#"[{"caller":"A"}]"#);
    process(&dedup, S1, SCOPE, &payload);
    assert_eq!(dedup.reset(), 1);
    assert_eq!(process(&dedup, S1, SCOPE, &payload).1, 0);
}

#[test]
fn a_closed_session_gets_no_history() {
    let dedup = Dedup::new(true, STANDARD);
    dedup.manage_sessions();
    let payload = bare(r#"["A"]"#);
    for _ in 0..2 {
        assert_eq!(process(&dedup, S1, SCOPE, &payload).1, 0, "не открыта");
    }
    dedup.register("s1");
    process(&dedup, S1, SCOPE, &payload);
    assert_eq!(process(&dedup, S1, SCOPE, &payload).1, 1);
    dedup.forget("s1");
    // Ответ, который досчитался после закрытия.
    assert_eq!(process(&dedup, S1, SCOPE, &payload).1, 0);
    assert_eq!(dedup.stats().0, 0);
}
