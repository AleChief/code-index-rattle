//! Ошибка инструмента: обычный ответ с полем `error`.

use ci_json::Json;

use crate::answer::{Fields, finish, put};

/// Ответ после срока. Он нужен не клиенту — тот уже получил отказ сервера, — а чтобы
/// недоделанное не ушло за готовое.
pub const LATE: &str = "вызов прерван: вышел срок `[mcp].tool_timeout_sec`";

#[derive(Debug, Clone, Default)]
pub struct GitError {
    details: Box<Details>,
}

#[derive(Debug, Clone, Default)]
struct Details {
    error: String,
    repo: String,
    path: Option<String>,
    /// `null`, если оригинал не запускал git.
    stderr: Option<String>,
    hint: Option<String>,
    configured_path: Option<String>,
    upper_bound: Option<String>,
    input: Option<String>,
}

impl GitError {
    pub fn new(repo: &str, message: &str) -> GitError {
        let details = Details {
            error: message.to_string(),
            repo: repo.to_string(),
            ..Details::default()
        };
        GitError {
            details: Box::new(details),
        }
    }

    /// Git вернул ненулевой код и вывел `stderr`.
    pub fn failed(repo: &str, stderr: &str) -> GitError {
        GitError::new(repo, "git завершился с ошибкой").with_stderr(stderr)
    }

    pub fn with_path(mut self, path: &str) -> GitError {
        self.details.path = Some(path.to_string());
        self
    }

    pub fn with_stderr(mut self, stderr: &str) -> GitError {
        self.details.stderr = Some(stderr.trim().to_string());
        self
    }

    pub fn with_hint(mut self, hint: &str) -> GitError {
        self.details.hint = Some(hint.to_string());
        self
    }

    pub fn with_configured_path(mut self, path: &str) -> GitError {
        self.details.configured_path = Some(path.to_string());
        self
    }

    pub fn with_input(mut self, input: &str) -> GitError {
        self.details.input = Some(input.to_string());
        self
    }

    pub fn with_upper_bound(mut self, upper: &str) -> GitError {
        self.details.upper_bound = Some(upper.to_string());
        self
    }

    pub fn to_text(&self) -> String {
        let mut out: Fields = Vec::new();
        put(&mut out, "error", Json::text(self.details.error.as_str()));
        put(&mut out, "repo", Json::text(self.details.repo.as_str()));
        if let Some(path) = &self.details.path {
            put(&mut out, "path", Json::text(path.as_str()));
        }
        put(
            &mut out,
            "stderr",
            match &self.details.stderr {
                Some(text) => Json::text(text.as_str()),
                None => Json::Null,
            },
        );
        for (name, value) in [
            ("hint", &self.details.hint),
            ("configured_path", &self.details.configured_path),
            ("upper_bound", &self.details.upper_bound),
            ("input", &self.details.input),
        ] {
            if let Some(text) = value {
                put(&mut out, name, Json::text(text.as_str()));
            }
        }
        finish(out)
    }
}
