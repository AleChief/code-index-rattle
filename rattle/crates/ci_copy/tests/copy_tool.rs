//! Тесты оригинала, `crates/code-index-copy/tests/copy_tool.rs`.

mod common;

use ci_config::{daemon, serve};
use common::{
    Fixture, clean_command, failure, flag, git, index_mentions, number, report, set_mtime,
};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::PermissionsExt;

#[test]
fn copy_keeps_index_unchanged() {
    let fixture = Fixture::new("keeps");
    fixture.old_mtime();
    fixture.index();
    let (output, report) = fixture.run(&[]);
    assert_eq!(output.status.code(), Some(0));
    assert!(flag(&report, "db_transferred"));
    fixture.assert_unchanged();
}

#[test]
fn worktree_keeps_index_and_skips_hook() {
    let fixture = Fixture::new("hook");
    fixture.old_mtime();
    fixture.index();
    let hook = fixture.src.join(".git/hooks/post-checkout");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(&hook, "#!/bin/sh\ntouch hook-marker\n").unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    let report = fixture.worktree();
    assert!(flag(&report, "db_transferred"));
    assert!(!fixture.dest.join("hook-marker").exists());
    assert!(fixture.has_branch("copy-test"));
    fixture.assert_unchanged();
}

/// Запущенный из git-хука или `git rebase -x` процесс наследует переменные чужого
/// репозитория. Копия всё равно строится из исходника, а тот репозиторий не меняется.
#[test]
fn inherited_git_variables_do_not_redirect_copy() {
    for var in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        let fixture = Fixture::new(format!("inherited-{var}").as_str());
        fixture.index();
        let other = Fixture::new(format!("inherited-{var}-other").as_str());
        other.put("other.py", b"def other():\n    return 1\n");
        git(&other.src, &["add", "other.py"]);
        let value = match var {
            "GIT_DIR" => other.src.join(".git"),
            "GIT_WORK_TREE" => other.src.clone(),
            _ => other.src.join(".git/index"),
        };
        let before = fs::read(other.src.join(".git/index")).unwrap();
        let (output, report) = fixture.run_with_env(
            &["--worktree", "--branch", "copy-test"],
            &[(var, value.as_os_str())],
        );
        assert_eq!(output.status.code(), Some(0), "{var}: {}", report.to_text());
        assert!(
            fs::read(other.src.join(".git/index")).unwrap() == before,
            "{var}: индекс другого репозитория изменён"
        );
        assert!(!fixture.dest.join("other.py").exists(), "{var}");
        assert!(fixture.has_branch("copy-test"), "{var}");
        assert!(!other.has_branch("copy-test"), "{var}");
        let listed = git(&other.src, &["worktree", "list", "--porcelain"]);
        assert_eq!(listed.matches("worktree ").count(), 1, "{var}: {listed}");
        fixture.assert_unchanged();
    }
}

/// Настройки git из окружения действуют: неверное значение `core.autocrlf` останавливает
/// копирование на проверках.
#[test]
fn inherited_git_configuration_still_reaches_git() {
    let cases: [&[(&str, &str)]; 2] = [
        &[("GIT_CONFIG_PARAMETERS", "'core.autocrlf=bogus'")],
        &[
            ("GIT_CONFIG_COUNT", "1"),
            ("GIT_CONFIG_KEY_0", "core.autocrlf"),
            ("GIT_CONFIG_VALUE_0", "bogus"),
        ],
    ];
    for case in cases {
        let fixture = Fixture::new("configuration");
        let env: Vec<(&str, &OsStr)> = case.iter().map(|(k, v)| (*k, OsStr::new(*v))).collect();
        let (output, report) = fixture.run_with_env(&[], &env);
        assert_eq!(
            output.status.code(),
            Some(3),
            "{case:?}: {}",
            report.to_text()
        );
        assert_eq!(failure(&report, "stage"), "checks", "{case:?}");
        let message = failure(&report, "message");
        assert!(message.contains("core.autocrlf"), "{case:?}: {message}");
    }
}

fn check_marker_removed(name: &str, args: &[&str]) {
    let fixture = Fixture::new(name);
    fixture.old_mtime();
    let marker = "raresecrettokenquokka";
    let text = format!("# {marker}\ndef {marker}():\n    return '{marker}'\n");
    fixture.put("untracked.py", text.as_bytes());
    fixture.index();
    assert!(index_mentions(&fixture.src, marker));
    let (output, report) = fixture.run(args);
    assert_eq!(output.status.code(), Some(0));
    assert!(number(&report, "db_paths_removed") >= 1);
    let index = fixture.copied_index();
    assert!(index.files.iter().all(|file| file.path != "untracked.py"));
    assert!(!index_mentions(&fixture.dest, marker));
}

#[test]
fn removes_untracked_from_copy_database() {
    check_marker_removed("marker-copy", &[]);
}

#[test]
fn removes_untracked_from_worktree_database() {
    check_marker_removed("marker-worktree", &["--worktree", "--branch", "copy-test"]);
}

#[test]
fn modified_same_size_is_not_aligned() {
    let fixture = Fixture::new("same-size");
    fixture.old_mtime();
    fixture.index();
    fixture.put("sample.py", b"def sample():\n    return 11\n");
    fixture.index();
    let report = fixture.worktree();
    assert!(number(&report, "not_aligned_modified") >= 1);
    assert_eq!(number(&report, "db_paths_stale"), 1);
    // Худший случай: правка в исходнике и копия пришлись на одну секунду — время файла копии
    // совпадает с записанным в индексе. Файл всё равно должен перечитаться.
    let sample = fs::metadata(fixture.src.join("sample.py")).unwrap();
    set_mtime(&fixture.dest.join("sample.py"), sample.modified().unwrap());
    let stats = fixture.refreshed();
    assert_eq!(stats.added + stats.changed, 1, "{stats:?}");
}

#[test]
fn missing_database_is_reported() {
    let fixture = Fixture::new("no-index");
    let (output, report) = fixture.run(&[]);
    assert_eq!(output.status.code(), Some(0));
    assert!(!flag(&report, "db_transferred"));
    assert!(!report.get("db_note").unwrap().as_str().unwrap().is_empty());
    assert!(!fixture.dest.join(".code-index").exists());
}

#[test]
fn writes_parseable_configs() {
    let fixture = Fixture::new("configs");
    let home = fixture.home.to_str().unwrap();
    let (output, report) = fixture.run(&[
        "--index-home",
        home,
        "--port",
        "8123",
        "--alias",
        "example",
        "--language",
        "python",
    ]);
    assert_eq!(output.status.code(), Some(0));
    assert!(flag(&report, "configs_written"));
    let daemon = daemon::load(format!("{home}/daemon.toml").as_str()).unwrap();
    let serve = serve::load(format!("{home}/serve.toml").as_str()).unwrap();
    assert_eq!(daemon.cache_targets[0], "http://127.0.0.1:8123");
    assert_eq!(daemon.paths[0].alias.as_deref(), Some("example"));
    assert_eq!(daemon.paths[0].language.as_deref(), Some("python"));
    assert_eq!(daemon.paths[0].path, fixture.dest.to_str().unwrap());
    assert_eq!(serve.paths[0].alias, "example");
    assert_eq!(serve.paths[0].ip, "127.0.0.1");
    assert_eq!(serve.paths[0].port, Some(8123));
}

#[test]
fn occupied_destination_changes_nothing() {
    let fixture = Fixture::new("occupied");
    fs::create_dir(&fixture.dest).unwrap();
    fs::write(fixture.dest.join("keep.txt"), "keep").unwrap();
    let home = fixture.home.to_str().unwrap();
    let (output, _) = fixture.run(&[
        "--worktree",
        "--branch",
        "copy-test",
        "--index-home",
        home,
        "--port",
        "8123",
        "--alias",
        "example",
    ]);
    assert_eq!(output.status.code(), Some(4));
    assert_eq!(fixture.copied("keep.txt"), b"keep");
    assert!(!fixture.home.exists());
    assert!(!fixture.has_branch("copy-test"));
}

#[test]
fn rejects_subdirectory_and_non_git_source() {
    let fixture = Fixture::new("subdirectory");
    fs::create_dir(fixture.src.join("subdir")).unwrap();
    let mut command = clean_command(common::PROGRAM);
    command.arg(fixture.src.join("subdir")).arg(&fixture.dest);
    let (output, answer) = report(&mut command);
    assert_eq!(output.status.code(), Some(3));
    assert_eq!(failure(&answer, "stage"), "checks");
    // Временная папка тестов может лежать внутри чужого репозитория, поэтому граница
    // поиска задана явно.
    let mut command = clean_command(common::PROGRAM);
    command
        .arg(&fixture.temp)
        .arg(&fixture.dest)
        .env("GIT_CEILING_DIRECTORIES", fixture.temp.parent().unwrap());
    let (output, _) = report(&mut command);
    assert_eq!(output.status.code(), Some(3));
}

#[test]
fn failed_backup_rolls_back_worktree_and_branch() {
    let fixture = Fixture::new("rollback");
    fixture.put(".code-index/index.rattle", b"invalid index bytes");
    let (output, report) = fixture.run(&["--worktree", "--branch", "copy-test"]);
    assert_eq!(output.status.code(), Some(6));
    assert_eq!(failure(&report, "stage"), "backup");
    assert!(!failure(&report, "message").is_empty());
    assert!(!fixture.dest.exists());
    assert!(!fixture.has_branch("copy-test"));
}
