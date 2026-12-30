//! Отчёт о копировании: одна строка JSON в stdout. Имена и порядок полей — как у оригинала.

use ci_json::Json;

/// Код выхода программы.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ExitKind {
    Args = 2,
    Checks = 3,
    Occupied = 4,
    Copy = 5,
    Database = 6,
}

/// Время шагов в миллисекундах.
#[derive(Debug, Default)]
pub struct Timings {
    pub checks: u128,
    pub copy: u128,
    pub align: u128,
    pub backup: u128,
    pub cleanup: u128,
    pub configs: u128,
    pub total: u128,
}

#[derive(Debug)]
pub struct ErrorInfo {
    pub stage: String,
    pub message: String,
}

#[derive(Debug, Default)]
pub struct Rollback {
    pub files_removed: bool,
    pub index_home_removed: bool,
    pub branch_deleted: bool,
    pub branch_note: Option<String>,
}

#[derive(Debug, Default)]
pub struct Report {
    pub ok: bool,
    pub source: String,
    pub dest: String,
    pub mode: &'static str,
    pub branch: Option<String>,
    pub commit: Option<String>,
    pub eol_raw: bool,
    pub files_copied: usize,
    pub files_skipped: usize,
    pub mtime_aligned: usize,
    pub not_aligned_size: usize,
    pub not_aligned_modified: usize,
    pub not_aligned_missing: usize,
    pub index_config_copied: bool,
    pub db_transferred: bool,
    pub db_note: Option<String>,
    pub db_paths_removed: usize,
    pub db_paths_stale: usize,
    pub configs_written: bool,
    pub index_home: Option<String>,
    pub timings: Timings,
    pub error: Option<ErrorInfo>,
    pub rollback: Option<Rollback>,
}

fn field(name: &str, value: Json) -> (String, Json) {
    (name.to_string(), value)
}

fn count(value: usize) -> Json {
    Json::Int(i64::try_from(value).unwrap_or(i64::MAX))
}

fn millis(value: u128) -> Json {
    Json::Int(i64::try_from(value).unwrap_or(i64::MAX))
}

fn text_or_null(value: &Option<String>) -> Json {
    match value {
        Some(text) => Json::text(text.as_str()),
        None => Json::Null,
    }
}

impl Report {
    pub fn to_text(&self) -> String {
        let mut out = vec![
            field("ok", Json::Bool(self.ok)),
            field("source", Json::text(self.source.as_str())),
            field("dest", Json::text(self.dest.as_str())),
            field("mode", Json::text(self.mode)),
            field("branch", text_or_null(&self.branch)),
            field("commit", text_or_null(&self.commit)),
            field("eol_raw", Json::Bool(self.eol_raw)),
            field("files_copied", count(self.files_copied)),
            field("files_skipped", count(self.files_skipped)),
            field("mtime_aligned", count(self.mtime_aligned)),
            field("not_aligned_size", count(self.not_aligned_size)),
            field("not_aligned_modified", count(self.not_aligned_modified)),
            field("not_aligned_missing", count(self.not_aligned_missing)),
            field("index_config_copied", Json::Bool(self.index_config_copied)),
            field("db_transferred", Json::Bool(self.db_transferred)),
            field("db_note", text_or_null(&self.db_note)),
            field("db_paths_removed", count(self.db_paths_removed)),
            field("db_paths_stale", count(self.db_paths_stale)),
            // У порта нет таблиц полнотекстового поиска, которые нужно сжимать.
            field("fts_optimized", Json::Int(0)),
            field("configs_written", Json::Bool(self.configs_written)),
            field("index_home", text_or_null(&self.index_home)),
            field("timings_ms", self.timings.to_json()),
        ];
        if let Some(error) = &self.error {
            out.push(field(
                "error",
                Json::Object(vec![
                    field("stage", Json::text(error.stage.as_str())),
                    field("message", Json::text(error.message.as_str())),
                ]),
            ));
        }
        if let Some(rollback) = &self.rollback {
            out.push(field(
                "rollback",
                Json::Object(vec![
                    field("files_removed", Json::Bool(rollback.files_removed)),
                    field(
                        "index_home_removed",
                        Json::Bool(rollback.index_home_removed),
                    ),
                    field("branch_deleted", Json::Bool(rollback.branch_deleted)),
                    field("branch_note", text_or_null(&rollback.branch_note)),
                ]),
            ));
        }
        Json::Object(out).to_text()
    }
}

impl Timings {
    fn to_json(&self) -> Json {
        Json::Object(vec![
            field("checks", millis(self.checks)),
            field("copy", millis(self.copy)),
            field("align", millis(self.align)),
            field("backup", millis(self.backup)),
            field("cleanup", millis(self.cleanup)),
            field("configs", millis(self.configs)),
            field("total", millis(self.total)),
        ])
    }
}
