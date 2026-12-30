//! Общее для тестов: временный репозиторий и запуск `ci_copy`.
#![allow(dead_code)]

use ci_base::index::Index;
use ci_daemon::changes::{index_file, load};
use ci_index::{RefreshStats, build_index, default_options, refresh, save};
use ci_json::Json;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const PROGRAM: &str = env!("CARGO_BIN_EXE_ci_copy");

/// Процесс без переменных `GIT_*` из окружения тестов, кроме `GIT_CONFIG*`: ими песочницы
/// закрывают от git настройки машины.
pub fn clean_command(program: &str) -> Command {
    let mut command = Command::new(program);
    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy().to_ascii_uppercase();
        if name.starts_with("GIT_") && !name.starts_with("GIT_CONFIG") {
            command.env_remove(key);
        }
    }
    command
}

pub fn try_git(root: &Path, args: &[&str]) -> Output {
    clean_command("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .unwrap()
}

pub fn git(root: &Path, args: &[&str]) -> String {
    let output = try_git(root, args);
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

pub struct Fixture {
    pub temp: PathBuf,
    pub src: PathBuf,
    pub dest: PathBuf,
    pub home: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.temp);
    }
}

impl Fixture {
    /// Репозиторий с одним файлом. Имя должно быть своим у каждого теста.
    pub fn new(name: &str) -> Fixture {
        let temp = PathBuf::from(format!("{}/ci_copy-{name}", env!("CARGO_TARGET_TMPDIR")));
        let _ = fs::remove_dir_all(&temp);
        fs::create_dir_all(temp.join("source")).unwrap();
        let fixture = Fixture {
            src: temp.join("source"),
            dest: temp.join("destination"),
            home: temp.join("index-home"),
            temp,
        };
        git(&fixture.src, &["init", "-q", "-b", "main"]);
        fixture.put("sample.py", b"def sample():\n    return 10\n");
        fixture.commit("Initial");
        fixture
    }

    pub fn put(&self, name: &str, data: &[u8]) {
        let path = self.src.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }

    pub fn commit(&self, message: &str) {
        git(&self.src, &["add", "-A"]);
        let who = [
            "-c",
            "user.name=Example",
            "-c",
            "user.email=example@example.invalid",
        ];
        git(&self.src, &[&who[..], &["commit", "-qm", message]].concat());
    }

    pub fn index(&self) {
        let root = self.src.to_str().unwrap();
        let index = build_index(root, &default_options()).unwrap();
        save(&index, &index_file(root)).unwrap();
    }

    pub fn old_mtime(&self) {
        let time = UNIX_EPOCH + Duration::from_secs(1_577_836_800);
        set_mtime(&self.src.join("sample.py"), time);
    }

    pub fn command(&self) -> Command {
        let mut command = clean_command(PROGRAM);
        command.arg(&self.src).arg(&self.dest);
        command
    }

    pub fn run(&self, extra: &[&str]) -> (Output, Json) {
        self.run_with_env(extra, &[])
    }

    pub fn run_with_env(&self, extra: &[&str], env: &[(&str, &OsStr)]) -> (Output, Json) {
        let mut command = self.command();
        report(command.args(extra).envs(env.iter().copied()))
    }

    pub fn worktree(&self) -> Json {
        let (output, report) = self.run(&["--worktree", "--branch", "copy-test"]);
        assert_eq!(output.status.code(), Some(0), "{}", report.to_text());
        report
    }

    pub fn copied_index(&self) -> Index {
        load(self.dest.to_str().unwrap()).unwrap().index
    }

    pub fn refreshed(&self) -> RefreshStats {
        refresh(self.copied_index(), &default_options()).unwrap().1
    }

    pub fn assert_unchanged(&self) {
        let stats = self.refreshed();
        assert_eq!(
            (stats.added, stats.changed, stats.removed),
            (0, 0, 0),
            "{stats:?}"
        );
        assert!(stats.unchanged > 0);
    }

    pub fn has_branch(&self, name: &str) -> bool {
        let name = format!("refs/heads/{name}");
        let args = ["rev-parse", "--verify", "--quiet", name.as_str()];
        try_git(&self.src, &args).status.success()
    }

    pub fn copied(&self, name: &str) -> Vec<u8> {
        fs::read(self.dest.join(name)).unwrap()
    }
}

pub fn set_mtime(path: &Path, time: SystemTime) {
    let file = File::options().write(true).open(path).unwrap();
    file.set_modified(time).unwrap();
}

pub fn report(command: &mut Command) -> (Output, Json) {
    let output = command.output().unwrap();
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    assert_eq!(text.matches('\n').count(), 1, "{text}");
    match Json::parse(text.trim_end()) {
        Ok(report) => (output, report),
        Err(_) => panic!(
            "stdout: {text} stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        ),
    }
}

pub fn number(report: &Json, name: &str) -> i64 {
    report.get(name).unwrap().as_i64().unwrap()
}

pub fn flag(report: &Json, name: &str) -> bool {
    report.get(name).unwrap().as_bool().unwrap()
}

pub fn failure<'a>(report: &'a Json, name: &str) -> &'a str {
    let error = report.get("error").unwrap();
    error.get(name).unwrap().as_str().unwrap()
}

/// Есть ли текст хоть в одном файле папки индекса.
pub fn index_mentions(root: &Path, marker: &str) -> bool {
    let mut found = false;
    for entry in fs::read_dir(root.join(".code-index")).unwrap() {
        let bytes = fs::read(entry.unwrap().path()).unwrap();
        found |= bytes
            .windows(marker.len())
            .any(|part| part == marker.as_bytes());
    }
    found
}
