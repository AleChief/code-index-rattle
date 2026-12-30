//! Отстаёт ли индекс демона от своего: правило перехода serve назад на демона.

use ci_daemon::follower::lags;

fn disk<'a>(files: &'a [(&'a str, &'a str)]) -> impl FnMut(&str) -> Option<String> + 'a {
    move |path| {
        files
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, sum)| sum.to_string())
    }
}

#[test]
fn the_same_index_does_not_lag() {
    let files = [("a.py", "1"), ("b.py", "2")];
    assert!(!lags(&files, &files, disk(&[])));
}

#[test]
fn an_older_file_at_the_daemon_lags() {
    // Свой индекс уже видел версию 2, у демона 1, на диске 2.
    let own = [("a.py", "2")];
    let daemon = [("a.py", "1")];
    assert!(lags(&own, &daemon, disk(&[("a.py", "2")])));
    // Файл успели поменять ещё раз: чья версия новее, не узнать, ждём.
    assert!(lags(&own, &daemon, disk(&[("a.py", "3")])));
}

#[test]
fn a_newer_file_at_the_daemon_does_not_lag() {
    let own = [("a.py", "1")];
    let daemon = [("a.py", "2")];
    assert!(!lags(&own, &daemon, disk(&[("a.py", "2")])));
}

#[test]
fn a_file_the_daemon_has_not_seen_lags() {
    let own = [("a.py", "1"), ("new.py", "5")];
    let daemon = [("a.py", "1")];
    assert!(lags(&own, &daemon, disk(&[("a.py", "1"), ("new.py", "5")])));
    // Его уже удалили: у демона его и не должно быть.
    assert!(!lags(&own, &daemon, disk(&[("a.py", "1")])));
}

#[test]
fn a_removed_file_still_at_the_daemon_lags() {
    let own = [("a.py", "1")];
    let daemon = [("a.py", "1"), ("gone.py", "4")];
    assert!(lags(&own, &daemon, disk(&[("a.py", "1")])));
    // Файл появился на диске раньше, чем его увидел свой индекс: это не шаг назад.
    assert!(!lags(
        &own,
        &daemon,
        disk(&[("a.py", "1"), ("gone.py", "4")])
    ));
}
