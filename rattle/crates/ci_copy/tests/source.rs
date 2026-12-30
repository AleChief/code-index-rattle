//! Исходник: в него ничего не пишется, и его могут править, пока идёт копирование.

mod common;

use ci_index::{build_index, default_options};
use common::{Fixture, clean_command, failure, git, number, report, set_mtime};
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::symlink;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// `ссылка/..` — это папка над целью ссылки, а не над самой ссылкой: приёмник, который
/// выглядит посторонним, на деле лежит в исходнике.
#[test]
fn destination_that_leads_into_the_source_is_refused() {
    let tree = ["--worktree", "--branch", "copy-test"];
    for (name, args) in [("copy", &[][..]), ("tree", &tree[..])] {
        let fixture = Fixture::new(format!("through-link-{name}").as_str());
        fixture.put("d/inner.py", b"inner = 1\n");
        fixture.commit("two");
        symlink(fixture.src.join("d"), fixture.temp.join("link")).unwrap();
        let mut command = clean_command(common::PROGRAM);
        command
            .arg(&fixture.src)
            .arg(fixture.temp.join("link/../copy"))
            .args(args);
        let (output, answer) = report(&mut command);
        assert_eq!(output.status.code(), Some(2), "{}", answer.to_text());
        assert_eq!(
            failure(&answer, "message"),
            "исходник и приёмник вложены друг в друга"
        );
        assert!(!fixture.src.join("copy").exists());
        assert!(!fixture.temp.join("copy").exists());
        assert!(!fixture.has_branch("copy-test"));
    }
}

/// Та же запись пути, но мимо исходника: копия и рабочее дерево оказываются в одном месте.
#[test]
fn destination_behind_a_link_is_one_folder_for_every_step() {
    let fixture = Fixture::new("behind-link");
    fixture.old_mtime();
    fixture.index();
    fs::create_dir_all(fixture.temp.join("other/deep")).unwrap();
    symlink(fixture.temp.join("other/deep"), fixture.temp.join("link")).unwrap();
    let mut command = clean_command(common::PROGRAM);
    command
        .arg(&fixture.src)
        .arg(fixture.temp.join("link/../copy"))
        .args(["--worktree", "--branch", "copy-test"]);
    let (output, answer) = report(&mut command);
    assert_eq!(output.status.code(), Some(0), "{}", answer.to_text());
    assert_eq!(number(&answer, "files_copied"), 1);
    assert!(fixture.temp.join("other/copy/sample.py").exists());
    assert!(!fixture.temp.join("copy").exists());
}

const FIRST: u64 = 1_600_000_000;

fn place_version(fixture: &Fixture, number: u64) {
    let spare = fixture.temp.join("spare");
    let mut file = File::create(&spare).unwrap();
    file.write_all(format!("{number:010}\n").as_bytes())
        .unwrap();
    file.write_all(&vec![b'x'; 4_000_000]).unwrap();
    drop(file);
    set_mtime(&spare, UNIX_EPOCH + Duration::from_secs(FIRST + number));
    fs::rename(&spare, fixture.src.join("sample.py")).unwrap();
}

/// Демон копии верит размеру и времени файла. Если содержимое взято от одной версии, а
/// время от следующей, он правки не увидит никогда.
#[test]
fn content_and_time_of_a_copy_are_of_one_version() {
    let fixture = Fixture::new("edited-while-copied");
    place_version(&fixture, 0);
    fixture.commit("two");
    let is_done = Arc::new(AtomicBool::new(false));
    std::thread::scope(|scope| {
        let stop = is_done.clone();
        let fixture = &fixture;
        scope.spawn(move || {
            let mut number = 0;
            while !stop.load(Ordering::Relaxed) {
                number += 1;
                place_version(fixture, number);
            }
        });
        let mut wrong = Vec::new();
        for _ in 0..40 {
            let (output, _) = fixture.run(&[]);
            let copied = fixture.copied("sample.py");
            let written: u64 = std::str::from_utf8(&copied[..10]).unwrap().parse().unwrap();
            let time = fs::metadata(fixture.dest.join("sample.py")).unwrap();
            let time = time.modified().unwrap();
            // Файл, который не успокоился, остаётся со своим временем.
            let is_own = time > SystemTime::now() - Duration::from_secs(600);
            let expected = UNIX_EPOCH + Duration::from_secs(FIRST + written);
            if output.status.code() != Some(0) || (!is_own && time != expected) {
                wrong.push(written);
            }
            fs::remove_dir_all(&fixture.dest).unwrap();
        }
        is_done.store(true, Ordering::Relaxed);
        assert!(wrong.is_empty(), "{wrong:?}");
    });
}

/// После коммита в исходнике остаётся прежняя запись `$Id: …$`, а в копию git кладёт новую
/// той же длины. В индексе исходника — прежняя, и время файла не должно её узаконить.
#[test]
fn ident_of_the_previous_commit_is_read_again() {
    let fixture = Fixture::new("ident-old");
    fixture.put(".gitattributes", b"*.py ident\n");
    fixture.put("sample.py", b"# $Id$\nnumber = 1\n");
    fixture.commit("two");
    fs::remove_file(fixture.src.join("sample.py")).unwrap();
    git(&fixture.src, &["checkout", "--", "sample.py"]);
    let text = fs::read_to_string(fixture.src.join("sample.py")).unwrap();
    fixture.put("sample.py", text.replace("= 1", "= 2").as_bytes());
    fixture.old_mtime();
    fixture.commit("three");
    fixture.index();
    let report = fixture.worktree();
    assert_ne!(
        fixture.copied("sample.py"),
        fs::read(fixture.src.join("sample.py")).unwrap()
    );
    assert_eq!(number(&report, "not_aligned_modified"), 0);
    fixture.refreshed();
    let options = default_options();
    let fresh = build_index(fixture.dest.to_str().unwrap(), &options).unwrap();
    let (index, _) = ci_index::refresh(fixture.copied_index(), &options).unwrap();
    let hash = |index: &ci_base::index::Index| {
        let at = index.find("sample.py").unwrap();
        index.files[at].content_hash.clone()
    };
    assert_eq!(hash(&index), hash(&fresh));
}

/// Ссылка в никуда на месте приёмника — чужая: отказ её не стирает.
#[test]
fn a_dangling_link_in_place_of_the_destination_stays() {
    let fixture = Fixture::new("dangling-link");
    fixture.old_mtime();
    fixture.index();
    for mode in ["copy", "worktree"] {
        let dest = fixture.temp.join(format!("{mode}-link"));
        symlink(fixture.temp.join("nowhere"), &dest).unwrap();
        let mut command = clean_command(common::PROGRAM);
        command.arg(&fixture.src).arg(&dest);
        if mode == "worktree" {
            command.args(["--worktree", "--branch", "copy-test"]);
        }
        let output = command.output().unwrap();
        assert_eq!(output.status.code(), Some(5), "{output:?}");
        assert!(fs::symlink_metadata(&dest).is_ok(), "{mode}: {output:?}");
        assert!(!fixture.temp.join("nowhere").exists());
    }
}

/// Два запуска в один приёмник: получается у одного, и отказ второго не стирает готовую копию.
#[test]
fn of_two_runs_into_one_folder_one_wins() {
    let fixture = Fixture::new("two-runs");
    for number in 0..300 {
        fixture.put(&format!("d/f{number}.py"), b"x = 1\n");
    }
    fixture.commit("two");
    for round in 0..12 {
        let is_tree = round % 2 == 0;
        let dest = fixture.temp.join(format!("dest-{round}/."));
        let mut runs = Vec::new();
        for side in ["left", "right"] {
            let mut command = clean_command(common::PROGRAM);
            command.arg(&fixture.src).arg(&dest);
            if is_tree {
                command.args(["--worktree", "--branch", &format!("{side}-{round}")]);
            }
            runs.push(
                command
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .unwrap(),
            );
        }
        let mut codes = Vec::new();
        for mut run in runs {
            codes.push(run.wait().unwrap().code());
        }
        let won = codes.iter().filter(|code| **code == Some(0)).count();
        assert_eq!(won, 1, "{round}: {codes:?}");
        for number in 0..300 {
            assert!(
                dest.join(format!("d/f{number}.py")).exists(),
                "{round}: {codes:?}"
            );
        }
    }
}
