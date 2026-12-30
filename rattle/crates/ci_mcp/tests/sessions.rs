//! Сессии: хранение, вытеснение, повтор ответа, потоки уведомлений. Случаи хранения — из
//! `session_recovery/tests.rs` оригинала.

#[path = "../src/sessions.rs"]
#[allow(dead_code)]
mod sessions;

use ci_config::daemon::Sessions as Settings;
use sessions::{EventId, ReplyLimits, STANDARD, Session, Sessions, Turn};
use std::sync::Arc;
use std::time::{Duration, Instant};

const SHORT: Duration = Duration::from_millis(20);
const LONG: Duration = Duration::from_secs(10);
const HANDSHAKE: usize = 200;

fn settings(max_saved: usize) -> Settings {
    Settings {
        idle_sec: 300,
        retention_sec: 604_800,
        cleanup_sec: 900,
        max_saved,
    }
}

fn open(max_saved: usize) -> Sessions {
    Sessions::new(settings(max_saved)).unwrap()
}

fn text(value: &str) -> Arc<String> {
    Arc::new(value.to_string())
}

/// Отвечает сессии на новый запрос и возвращает его номер.
fn answer(session: &Session, value: &str) -> u64 {
    let (number, owner) = session.begin();
    assert!(session.complete(number, owner, &text(value)));
    session.end_writing();
    number
}

fn create(sessions: &Sessions) -> Arc<Session> {
    let (session, _) = sessions.create(HANDSHAKE).unwrap();
    session
}

#[test]
fn settings_that_contradict_each_other_are_refused() {
    let wrong = [
        Settings {
            idle_sec: 0,
            ..settings(1)
        },
        Settings {
            retention_sec: 10,
            ..settings(1)
        },
        Settings {
            cleanup_sec: 0,
            ..settings(1)
        },
        settings(0),
    ];
    for settings in wrong {
        assert!(Sessions::new(settings).is_err());
    }
}

#[test]
fn numbers_of_sessions_are_different_and_look_like_uuid() {
    let sessions = open(1000);
    let mut seen = Vec::new();
    for _ in 0..100 {
        let id = create(&sessions).id.clone();
        assert_eq!((id.len(), id.split('-').count()), (36, 5), "{id}");
        assert!(id.is_ascii() && !seen.contains(&id));
        seen.push(id);
    }
}

#[test]
fn the_session_idle_for_longest_is_forgotten_first() {
    let sessions = open(2);
    let (a, b) = (create(&sessions), create(&sessions));
    sessions.touch(&a);
    let (_, forgotten) = sessions.create(HANDSHAKE).unwrap();
    assert_eq!(
        forgotten,
        std::slice::from_ref(&b.id),
        "её историю отсева пора забыть"
    );
    let stats = sessions.stats();
    assert_eq!((stats.saved, stats.evicted), (2, 1));
    assert!(sessions.find(&a.id).is_some());
}

#[test]
fn a_thousand_recent_sessions_are_kept() {
    let sessions = open(1000);
    let mut ids = Vec::new();
    for _ in 0..1000 {
        ids.push(create(&sessions).id.clone());
    }
    sessions.touch(&sessions.find(&ids[0]).unwrap());
    let (_, forgotten) = sessions.create(HANDSHAKE).unwrap();
    assert_eq!(forgotten, [ids[1].clone()]);
    let stats = sessions.stats();
    assert_eq!((stats.saved, stats.bytes), (1000, 1000 * HANDSHAKE));
    for id in &ids {
        assert!(sessions.close(id));
        assert!(sessions.close(id), "повторное закрытие — не ошибка");
    }
    assert_eq!(sessions.stats().saved, 1);
}

#[test]
fn memory_for_handshakes_has_a_limit() {
    let sessions = open(10_000);
    let big = 63 * 1024;
    for _ in 0..525 {
        sessions.create(big).unwrap();
    }
    let stats = sessions.stats();
    assert!(stats.bytes <= 32 * 1024 * 1024 && stats.evicted > 0);
    // Слишком большое приветствие никого не вытесняет: оно не хранится само.
    let before = sessions.stats().saved;
    let (_, forgotten) = sessions.create(65 * 1024).unwrap();
    assert!(forgotten.is_empty());
    let stats = sessions.stats();
    assert_eq!((stats.saved, stats.oversized), (before, 1));
}

#[test]
fn an_expired_session_is_removed() {
    let sessions = Sessions::new(Settings {
        idle_sec: 1,
        retention_sec: 1,
        cleanup_sec: 1,
        max_saved: 5,
    })
    .unwrap();
    let (stale, used) = (create(&sessions), create(&sessions));
    std::thread::sleep(Duration::from_millis(700));
    sessions.touch(&used);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(sessions.clean(), std::slice::from_ref(&stale.id));
    assert!(sessions.find(&stale.id).is_none());
    assert!(
        sessions.find(&used.id).is_some(),
        "срок считается от запроса"
    );
    assert_eq!(sessions.stats().expired, 1);
}

#[test]
fn an_idle_session_goes_on_under_the_same_number() {
    let sessions = Sessions::new(Settings {
        idle_sec: 1,
        ..settings(5)
    })
    .unwrap();
    let session = create(&sessions);
    let (number, owner) = session.begin();
    assert!(session.complete(number, owner, &text("ответ")));
    session.end_writing();
    let (stream, _) = session.listen(None).unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    assert!(sessions.is_idle(&session));
    let again = sessions.find(&session.id).unwrap();
    assert_eq!(sessions.stats().loads, 1);
    assert_eq!(
        again.wait_notice(stream, 0, SHORT),
        Turn::End,
        "прежний поток кончился"
    );
    assert_eq!(again.take_over(number), None, "прежний ответ забыт");
    assert_eq!(again.begin().0, 0, "счёт запросов начат заново");
    assert!(sessions.find(&session.id).is_some());
    assert_eq!(sessions.stats().loads, 1, "продолжена один раз");
}

#[test]
fn a_lost_answer_is_repeated() {
    let sessions = open(5);
    let session = create(&sessions);
    let (number, owner) = session.begin();
    // Клиент потерял соединение, пока ответ считался.
    let next = session.take_over(number).unwrap();
    assert_eq!(session.wait_reply(number, next, SHORT), Turn::Nothing);
    assert!(
        !session.complete(number, owner, &text("ответ")),
        "отдаст новый поток"
    );
    let message = Turn::Message(1, text("ответ"));
    assert_eq!(session.wait_reply(number, next, LONG), message);
    let last = session.take_over(number).unwrap();
    assert_eq!(session.wait_reply(number, next, LONG), Turn::End);
    assert_eq!(session.wait_reply(number, last, LONG), message);
    assert_eq!(session.take_over(number + 1), None);
}

#[test]
fn only_the_last_answers_are_kept() {
    let sessions = open(5);
    let session = create(&sessions);
    let (waiting, _) = session.begin();
    for _ in 0..40 {
        answer(&session, "ответ");
    }
    assert!(session.take_over(40).is_some());
    assert!(session.take_over(1).is_none());
    assert!(
        session.take_over(waiting).is_some(),
        "незаконченный остаётся"
    );
}

#[test]
fn answers_of_silent_sessions_are_forgotten_in_time() {
    let limits = ReplyLimits {
        time: Duration::from_millis(100),
        ..STANDARD
    };
    let sessions = Sessions::with_limits(settings(5), limits).unwrap();
    let (first, second) = (create(&sessions), create(&sessions));
    let (waiting, owner) = first.begin();
    let numbers = (answer(&first, "ответ"), answer(&second, "другой"));
    assert_eq!(sessions.forget_replies(), "ответ".len() + "другой".len());
    std::thread::sleep(Duration::from_millis(150));
    // Сами сессии больше ни о чём не просят.
    assert_eq!(sessions.forget_replies(), 0);
    assert_eq!(first.take_over(numbers.0), None);
    assert_eq!(second.take_over(numbers.1), None);
    assert!(
        first.complete(waiting, owner, &text("поздний")),
        "ответ, который ещё ждут, срока не имеет"
    );
    assert!(first.take_over(waiting).is_some());
}

#[test]
fn memory_for_answers_of_all_sessions_has_a_limit() {
    let limits = ReplyLimits {
        bytes: 1000,
        ..STANDARD
    };
    let sessions = Sessions::with_limits(settings(50), limits).unwrap();
    let big = "a".repeat(300);
    let mut asked = Vec::new();
    for _ in 0..10 {
        let session = create(&sessions);
        let (waiting, _) = session.begin();
        let number = answer(&session, big.as_str());
        assert!(sessions.forget_replies() <= limits.bytes);
        asked.push((session, waiting, number));
    }
    let mut left = Vec::new();
    for (session, waiting, number) in &asked {
        assert!(session.take_over(*waiting).is_some(), "ответ ещё ждут");
        left.push(session.take_over(*number).is_some());
    }
    let expected: Vec<bool> = (0..10).map(|at| at >= 7).collect();
    assert_eq!(left, expected, "первыми уходят самые старые");
    // Ответ больше предела остаётся один: его могут ждать прямо сейчас.
    let session = create(&sessions);
    let huge = "b".repeat(5000);
    let number = answer(&session, huge.as_str());
    assert_eq!(sessions.forget_replies(), huge.len());
    let owner = session.take_over(number).unwrap();
    let message = Turn::Message(1, text(huge.as_str()));
    assert_eq!(session.wait_reply(number, owner, SHORT), message);
}

#[test]
fn answers_go_away_with_their_session() {
    let sessions = Sessions::new(Settings {
        idle_sec: 1,
        ..settings(5)
    })
    .unwrap();
    let (closed, idle) = (create(&sessions), create(&sessions));
    let (late, owner) = closed.begin();
    answer(&closed, "ответ");
    answer(&idle, "другой");
    closed.end_writing();
    assert!(sessions.close(&closed.id));
    assert_eq!(sessions.forget_replies(), "другой".len());
    assert!(!closed.complete(late, owner, &text("поздний")));
    assert_eq!(sessions.forget_replies(), "другой".len());
    std::thread::sleep(Duration::from_millis(1100));
    assert!(sessions.find(&idle.id).is_some());
    assert_eq!(sessions.forget_replies(), 0);
}

#[test]
fn notices_go_to_one_stream_and_wait_for_it() {
    let sessions = open(5);
    let session = create(&sessions);
    sessions.notify("первое");
    let (stream, from) = session.listen(None).unwrap();
    assert_eq!(from, 0);
    let first = Turn::Message(0, text("первое"));
    assert_eq!(session.wait_notice(stream, 0, SHORT), first);
    assert_eq!(session.wait_notice(stream, 1, SHORT), Turn::Nothing);
    // Второй поток той же сессии лишь держит соединение.
    let (shadow, _) = session.listen(None).unwrap();
    sessions.notify("второе");
    let second = Turn::Message(1, text("второе"));
    assert_eq!(session.wait_notice(shadow, 1, SHORT), Turn::Nothing);
    assert_eq!(session.wait_notice(stream, 1, SHORT), second);
    // Клиент вернулся и просит всё после первого.
    session.leave(stream);
    let (stream, from) = session.listen(Some(1)).unwrap();
    assert_eq!(session.wait_notice(stream, from, SHORT), second);
    session.leave(stream);
    assert!(session.listen(Some(7)).is_err(), "такого события не было");
}

#[test]
fn a_stream_that_fell_behind_goes_on_with_the_oldest_notice() {
    let sessions = open(5);
    let session = create(&sessions);
    let (stream, from) = session.listen(None).unwrap();
    for number in 0..20 {
        sessions.notify(format!("{number}").as_str());
    }
    let expected = Turn::Message(4, text("4"));
    assert_eq!(session.wait_notice(stream, from, SHORT), expected);
}

#[test]
fn abandoned_streams_do_not_pile_up() {
    let sessions = open(5);
    let session = create(&sessions);
    let (primary, _) = session.listen(None).unwrap();
    let (oldest, _) = session.listen(None).unwrap();
    for _ in 0..32 {
        session.listen(None).unwrap();
    }
    assert_eq!(session.wait_notice(oldest, 0, SHORT), Turn::End);
    assert_eq!(session.wait_notice(primary, 0, SHORT), Turn::Nothing);
}

#[test]
fn closing_waits_for_the_answer_being_written() {
    let sessions = Arc::new(open(5));
    let (session, other) = (create(&sessions), create(&sessions));
    let (stream, _) = session.listen(None).unwrap();
    session.begin();
    let closer = {
        let (sessions, id) = (sessions.clone(), session.id.clone());
        std::thread::spawn(move || sessions.close(&id))
    };
    std::thread::sleep(Duration::from_millis(100));
    assert!(!closer.is_finished());
    assert!(sessions.close(&other.id), "остальных это не держит");
    session.end_writing();
    assert!(closer.join().unwrap());
    assert_eq!(session.wait_notice(stream, 0, LONG), Turn::End);
    assert!(sessions.find(&session.id).is_none());
    assert!(sessions.close(&session.id), "ждать больше некого");
}

#[test]
fn closing_does_not_wait_forever() {
    let sessions = open(5);
    let session = create(&sessions);
    let (number, owner) = session.begin();
    let started = Instant::now();
    assert!(!sessions.close(&session.id));
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(
        !session.complete(number, owner, &text("поздно")),
        "сессии уже нет"
    );
}

#[test]
fn event_numbers_are_read() {
    let read = |text: &str| EventId::read(text).map(|id| (id.index, id.request));
    assert_eq!(read("5"), Some((5, None)));
    assert_eq!(read("1/7"), Some((1, Some(7))));
    for text in ["", "/", "x", "1/", "/1", "-1", "1/x", "1/2/3"] {
        assert_eq!(read(text), None, "{text}");
    }
}
