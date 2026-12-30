//! Временный репозиторий с индексом порта для тестов.
#![allow(dead_code)]

use ci_guard::config::Config;
use ci_guard::paths::{Root, norm_prefix};
use ci_json::Json;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime};

static NEXT: AtomicUsize = AtomicUsize::new(0);

pub struct Folder {
    pub root: PathBuf,
}

impl Folder {
    pub fn new() -> Folder {
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("ci_guard-{}-{number}", std::process::id());
        let root = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        Folder {
            root: std::fs::canonicalize(&root).unwrap(),
        }
    }

    pub fn path(&self, name: &str) -> String {
        self.root.join(name).to_str().unwrap().to_string()
    }

    pub fn write(&self, name: &str, bytes: &[u8]) -> String {
        let path = self.root.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        path.to_str().unwrap().to_string()
    }

    /// Индексирует каталог так же, как программа порта: индекс и список файлов.
    pub fn index(&self, name: &str) -> String {
        let root = self.path(name);
        let index = ci_index::build_index(root.as_str(), &ci_index::default_options()).unwrap();
        ci_index::save(
            &index,
            self.path(format!("{name}/.code-index/index.rattle").as_str())
                .as_str(),
        )
        .unwrap();
        root
    }

    /// Правка файла после индексации.
    pub fn touch(&self, name: &str) {
        let file = std::fs::File::options()
            .write(true)
            .open(self.root.join(name))
            .unwrap();
        file.set_modified(SystemTime::now() + Duration::from_secs(60))
            .unwrap();
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

pub fn config(roots: &[(&str, &str)]) -> Config {
    let mut list = Vec::new();
    for (path, alias) in roots {
        list.push(Root {
            path: norm_prefix(path),
            alias: alias.to_string(),
        });
    }
    Config {
        roots: list,
        events_db: None,
    }
}

pub fn object(fields: &[(&str, Json)]) -> Json {
    let mut out = Vec::new();
    for (name, value) in fields {
        out.push((name.to_string(), value.clone()));
    }
    Json::Object(out)
}

pub fn payload(tool: &str, input: Json, cwd: &str) -> String {
    object(&[
        ("cwd", Json::text(cwd)),
        ("tool_name", Json::text(tool)),
        ("tool_input", input),
    ])
    .to_text()
}

/// Решение хука словом из набора проб и весь ответ.
pub fn verdict(config: &Config, input: &str, prefix: &str) -> (&'static str, String) {
    let answer = ci_guard::answer(config, input, prefix, Instant::now()).unwrap_or_default();
    let word = if answer.contains("\"deny\"") {
        "ОТКАЗ"
    } else if answer.contains("\"allow\"") {
        "РАЗРЕШЕНО"
    } else if answer.is_empty() {
        "пропуск"
    } else {
        "ДРУГОЕ"
    };
    (word, answer)
}
