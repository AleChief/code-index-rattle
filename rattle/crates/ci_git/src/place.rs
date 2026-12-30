//! Где лежит репозиторий инструмента и как в нём находятся ревизии и пути.
//!
//! Входные пути — от корня индекса. Для рабочего дерева пути в ответах тоже от него,
//! для bare-репозитория — от корня репозитория.

use ci_json::Json;

use crate::GitRepo;
use crate::approxidate::approxidate;
use crate::clock::Clock;
use crate::failure::GitError;
use crate::moment::{Moment, now_in, parse_moment};
use crate::object::{Details, parse_details};
use crate::odb::Kind;
use crate::oid::Oid;
use crate::repo::Repo;
use crate::revparse::{self, verify};
use crate::tz::Zone;
use crate::walk::last_before;

pub struct Place {
    pub alias: String,
    pub repo: Repo,
    pub bare: bool,
    /// Корень индекса от корня рабочего дерева; у bare пусто.
    prefix: String,
}

/// Ревизия или дата, приведённая к коммиту.
#[derive(Clone)]
pub struct Revision {
    pub input: String,
    pub hash: Oid,
    date: String,
    subject: String,
    resolved_as: &'static str,
    zone: String,
    resolved_at: String,
}

impl Revision {
    pub fn to_json(&self) -> Json {
        let hash = self.hash.to_hex();
        Json::Object(vec![
            ("input".to_string(), Json::text(self.input.as_str())),
            ("resolved_hash".to_string(), Json::text(hash.as_str())),
            ("hash".to_string(), Json::text(hash.as_str())),
            ("date".to_string(), Json::text(self.date.as_str())),
            ("subject".to_string(), Json::text(self.subject.as_str())),
            ("resolved_as".to_string(), Json::text(self.resolved_as)),
            ("timezone".to_string(), Json::text(self.zone.as_str())),
            (
                "resolved_at".to_string(),
                Json::text(self.resolved_at.as_str()),
            ),
        ])
    }
}

/// Настоящий путь; если его нет, то записанный.
fn real(path: &str) -> std::path::PathBuf {
    match std::fs::canonicalize(path) {
        Ok(path) => path,
        Err(_) => std::path::PathBuf::from(path),
    }
}

impl Place {
    /// Находит репозиторий по настроенному пути.
    pub fn discover(target: &GitRepo, clock: Clock) -> Result<Place, GitError> {
        let alias = target.alias;
        let root = target.index.root.as_str();
        let configured = target.git_path.unwrap_or(root);
        let mut repo = match Repo::open_until(configured, clock) {
            Ok(repo) => repo,
            Err(stderr) => {
                return Err(GitError::new(
                    alias,
                    "не удалось обнаружить git-репозиторий по настроенному пути",
                )
                .with_configured_path(configured)
                .with_stderr(stderr.as_str())
                .with_hint(
                    "проверьте git_path: путь должен указывать на рабочий каталог или \
                     bare-репозиторий",
                ));
            }
        };
        let bare = repo.bare;
        let shallow = repo.shallow;
        let mut prefix = String::new();
        if bare {
            // Путь к репозиторию без рабочего дерева от текущей папки не зависит.
            repo.prefix.clear();
        } else {
            let top = match &repo.work_tree {
                Some(top) => top.clone(),
                None => {
                    return Err(GitError::new(
                        alias,
                        "rev-parse --show-toplevel завершился с ошибкой",
                    )
                    .with_configured_path(configured)
                    .with_stderr("fatal: this operation must be run in a work tree"));
                }
            };
            let real_root = real(root);
            match real_root.strip_prefix(real(top.as_str())) {
                Ok(rest) => prefix = rest.to_string_lossy().into_owned(),
                Err(_) => {
                    let message = format!(
                        "индексный корень '{root}' находится вне рабочего дерева git '{top}'"
                    );
                    return Err(GitError::new(alias, message.as_str())
                        .with_configured_path(configured)
                        .with_hint(
                            "git_path должен указывать на дерево, содержащее корень индекса",
                        ));
                }
            }
        }
        if shallow {
            return Err(GitError::new(
                alias,
                "история репозитория обрезана (shallow clone): git-инструменты требуют полной \
                 истории",
            )
            .with_configured_path(configured)
            .with_hint(
                "выполните `git fetch --unshallow` в клоне; сам инструмент fetch не запускает",
            ));
        }
        if !bare && configured != root {
            // Остальные команды оригинал запускает из корня индекса.
            repo = match Repo::open_until(root, clock) {
                Ok(repo) => repo,
                Err(stderr) => return Err(GitError::failed(alias, stderr.as_str())),
            };
        }
        Ok(Place {
            alias: alias.to_string(),
            repo,
            bare,
            prefix,
        })
    }

    pub fn error(&self, message: &str) -> GitError {
        GitError::new(self.alias.as_str(), message)
    }

    pub fn failed(&self, stderr: &str) -> GitError {
        GitError::failed(self.alias.as_str(), stderr)
    }

    /// Путь индекса от корня репозитория.
    pub fn repo_path(&self, index_path: &str) -> String {
        if self.bare || self.prefix.is_empty() {
            return index_path.to_string();
        }
        let mut out = String::new();
        for part in self.prefix.split('/').chain(index_path.split('/')) {
            if part.is_empty() || part == "." || part == ".." {
                continue;
            }
            if !out.is_empty() {
                out.push('/');
            }
            out.push_str(&part.replace('\\', "/"));
        }
        out
    }

    /// Проверка пути из аргументов.
    pub fn check_path(&self, path: &str) -> Result<(), GitError> {
        if path.is_empty() {
            return Err(self.error("путь не может быть пустым"));
        }
        let message = if path.contains('\0') {
            "путь содержит NUL"
        } else if path.starts_with('/') {
            "абсолютный путь не принимается: нужен путь от корня индекса"
        } else if path.split('/').any(|part: &str| part == "..") {
            "путь не может выходить за корень через '..'"
        } else {
            return Ok(());
        };
        Err(self.error(message).with_path(path))
    }

    pub fn positive(
        &self,
        value: Option<usize>,
        default: usize,
        field: &str,
    ) -> Result<usize, GitError> {
        match value {
            Some(0) => Err(self.error(format!("{field} должен быть положительным").as_str())),
            Some(value) => Ok(value),
            None => Ok(default),
        }
    }

    /// Поля коммита: дата, автор, тема.
    pub fn details(&mut self, oid: &Oid) -> Result<Details, GitError> {
        let details = match self.repo.odb.read(oid) {
            Ok(object) if object.kind == Kind::Commit => parse_details(&object.data),
            _ => Err(format!("fatal: bad object {}", oid.to_hex())),
        };
        match details {
            Ok(details) => Ok(details),
            Err(stderr) => Err(self.failed(stderr.as_str())),
        }
    }

    fn revision(
        &mut self,
        input: &str,
        hash: Oid,
        found: Option<Moment>,
        tz: Option<&str>,
    ) -> Result<Revision, GitError> {
        let details = self.details(&hash)?;
        let now = now_in(tz);
        let (resolved_as, zone) = match found {
            Some(moment) => ("date", moment.offset),
            None => ("rev", now.offset),
        };
        Ok(Revision {
            input: input.to_string(),
            hash,
            date: details.date,
            subject: String::from_utf8_lossy(&details.subject).into_owned(),
            resolved_as,
            zone,
            resolved_at: now.text,
        })
    }

    /// Ревизия, а если такой нет — дата. `upper` — коммит, от которого искать дату;
    /// без него это `HEAD`.
    pub fn resolve(
        &mut self,
        input: &str,
        upper: Option<Oid>,
        end_of_day: bool,
        tz: Option<&str>,
    ) -> Result<Revision, GitError> {
        if input.trim().is_empty() {
            return Err(self.error("пустая ревизия"));
        }
        if input.starts_with('-') {
            return Err(self
                .error("ревизия не может начинаться с '-'")
                .with_input(input));
        }
        if input.contains('\0') {
            let stderr = "nul byte found in provided data";
            return Err(self.error(format!("не удалось запустить git: {stderr}").as_str()));
        }
        if let Some(text) = verify(&mut self.repo, format!("{input}^{{commit}}").as_str()) {
            if let Some(oid) = Oid::from_hex(text.as_bytes()) {
                return self.revision(input, oid, None, tz);
            }
        }
        let moment = parse_moment(self.alias.as_str(), input, end_of_day, tz)?;
        let start = match upper {
            Some(oid) => Some(oid),
            None => match verify(&mut self.repo, "HEAD^{commit}") {
                Some(text) => Oid::from_hex(text.as_bytes()),
                None => None,
            },
        };
        let start = match start {
            Some(oid) => oid,
            None => {
                return Err(self.failed(
                    "fatal: ambiguous argument 'HEAD': unknown revision or path not in the \
                     working tree.\nUse '--' to separate paths from revisions, like this:\n\
                     'git <command> [<revision>...] -- [<file>...]'",
                ));
            }
        };
        let (limit, _) = approxidate(moment.text.as_str(), revparse::now(), &Zone::system());
        let found = match last_before(&mut self.repo, &start, limit) {
            Ok(found) => found,
            Err(stderr) => return Err(self.failed(stderr.as_str())),
        };
        match found {
            Some(oid) => self.revision(input, oid, Some(moment), tz),
            None => {
                let upper = match upper {
                    Some(oid) => oid.to_hex(),
                    None => "HEAD".to_string(),
                };
                let message = format!(
                    "для даты '{input}' не найден коммит не позже {}",
                    moment.text
                );
                Err(self
                    .error(message.as_str())
                    .with_input(input)
                    .with_upper_bound(upper.as_str())
                    .with_hint(
                        "дата раскрывается в локальной зоне исполняющей машины; проверьте дату \
                         и границу",
                    ))
            }
        }
    }

    /// Снимки `from` и `to`. `to` раскрывается первым и ограничивает `from`; без `from`
    /// это тот же снимок.
    pub fn range(
        &mut self,
        from: Option<&str>,
        to: Option<&str>,
        tz: Option<&str>,
    ) -> Result<(Revision, Revision), GitError> {
        let to = self.resolve(to.unwrap_or("HEAD"), None, true, tz)?;
        let from = match from {
            Some(input) => self.resolve(input, Some(to.hash), false, tz)?,
            None => to.clone(),
        };
        Ok((from, to))
    }
}
