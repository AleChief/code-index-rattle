//! Сколько папка ждёт непрочитанный файл и как называет его в состоянии.

use ci_daemon::state::State;
use ci_daemon::unread::{MOST_NAMES, Unread};
use std::time::{Duration, Instant};

fn names(count: usize) -> Vec<String> {
    let mut out = Vec::new();
    for number in 0..count {
        out.push(format!("f{number:03}.py"));
    }
    out
}

/// Тест оригинала «после частых повторов файл остаётся в списке».
#[test]
fn the_folder_stops_waiting_but_still_names_the_file() {
    let start = Instant::now();
    let at = |seconds| start + Duration::from_secs(seconds);
    let one = names(1);
    let mut unread = Unread::default();
    for seconds in [0, 2, 50, 111] {
        assert!(unread.update(one.iter(), at(seconds)).is_empty());
        assert_eq!(unread.waiting(), 1);
    }
    assert_eq!(unread.update(one.iter(), at(112)), one);
    assert_eq!(unread.waiting(), 0);
    let list = unread.list().unwrap();
    assert_eq!((list.count, list.paths), (1, one.clone()));
    // О том, что ждать перестали, говорится один раз, и папка больше не закрывается.
    assert!(unread.update(one.iter(), at(113)).is_empty());
    assert_eq!(unread.waiting(), 0);

    // Другого файла папка ждёт свой срок.
    let two = names(2);
    assert!(unread.update(two.iter(), at(200)).is_empty());
    assert_eq!((unread.waiting(), unread.list().unwrap().count), (1, 2));
    // Прочитанный уходит, а вернувшись, ждёт сначала.
    assert!(unread.update(two[1..].iter(), at(201)).is_empty());
    assert!(unread.update(two.iter(), at(311)).is_empty());
    assert_eq!(unread.waiting(), 2);
    assert_eq!(unread.update(two.iter(), at(312)), two[1..]);
    assert!(unread.update([].iter(), at(313)).is_empty());
    assert_eq!((unread.waiting(), unread.list()), (0, None));
}

#[test]
fn only_the_first_names_are_listed() {
    let all = names(MOST_NAMES + 5);
    let list = ci_daemon::unread::list(all.iter()).unwrap();
    assert_eq!(list.count, all.len());
    assert_eq!(list.paths, all[..MOST_NAMES]);
}

/// Тест оригинала `unread_files_outlive_status_changes`.
#[test]
fn unread_files_outlive_status_changes() {
    let state = State::new();
    state.apply(&["/a".to_string()]);
    let unread = ci_daemon::unread::list(names(1).iter());
    state.set_unread("/a", unread.clone());
    state.set_error("/a", "ошибка");
    state.set_status("/a", ci_daemon::ipc::PathStatus::Ready);
    assert_eq!(state.all()[0].unread_files, unread);
}
