//! То немногое, что тесты берут из `code-index-core`: чтение базы индекса и перечень инструментов со страницами.

pub mod storage {
    use serde_json::{Value, json};
    use std::path::{Path, PathBuf};
    use std::process::Command;

    /// Индекс папки. Запросы к нему выполняет `bsl_sql`.
    pub struct Storage {
        root: PathBuf,
    }

    pub struct Row(Vec<Value>);

    impl Row {
        pub fn get<T: serde::de::DeserializeOwned>(&self, at: usize) -> Result<T, String> {
            serde_json::from_value(self.0[at].clone()).map_err(|error| error.to_string())
        }
    }

    impl Storage {
        /// `db` — `ПАПКА/.code-index/index.db`.
        pub fn open_file(db: &Path) -> Result<Storage, String> {
            let root = db.parent().and_then(Path::parent).ok_or("нет папки")?;
            Ok(Storage {
                root: root.to_path_buf(),
            })
        }

        pub fn conn(&self) -> &Storage {
            self
        }

        pub fn query_row<T>(
            &self,
            sql: &str,
            _params: [(); 0],
            read: impl FnOnce(&Row) -> Result<T, String>,
        ) -> Result<T, String> {
            // Язык задан явно: без `Configuration.xml` папка на 1С не похожа, а таблицы у неё спрашивают.
            let home = self.root.with_extension("sql-home");
            std::fs::create_dir_all(&home).unwrap();
            let config = home.join("daemon.toml");
            let text = format!("[[paths]]\npath = '{}'\nalias = 'r'\nlanguage = 'bsl'\n", self.root.display());
            std::fs::write(&config, text).unwrap();
            let output = Command::new(env!("PORT"))
                .args(["call", "--config"])
                .arg(&config)
                .args(["bsl_sql", &json!({"repo": "r", "sql": sql}).to_string()])
                .env("CODE_INDEX_HOME", &home)
                .output()
                .map_err(|error| error.to_string())?;
            let text = String::from_utf8_lossy(&output.stdout);
            let answer: Value = serde_json::from_str(&text).map_err(|_| text.to_string())?;
            let rows = answer["result"]["rows"].as_array().ok_or(text.to_string())?;
            let first = rows.first().and_then(Value::as_array).ok_or("строк нет")?;
            read(&Row(first.clone()))
        }

        pub fn execute(&self, sql: &str, _params: [(); 0]) -> Result<usize, String> {
            Err(format!("записи в порте нет: {sql}"))
        }
    }
}

pub mod mcp {
    pub mod page {
        include!(concat!(env!("OUT_DIR"), "/paged_tools.rs"));
    }
}
