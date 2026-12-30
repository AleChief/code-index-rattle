//! Список репозиториев сервера из `daemon.toml` и `serve.toml`.

use crate::daemon::DaemonConfig;
use crate::home;
use crate::serve::ServeConfig;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct GitSettings {
    pub is_enabled: bool,
    /// Папка с `.git`, если она выше корня выгрузки. Без `git = true` не действует.
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FederatedRepo {
    pub alias: String,
    pub ip: String,
    /// Порт `serve` на той машине.
    pub port: u16,
    /// Корень; `None` — репозиторий на другой машине.
    pub root: Option<String>,
    pub git: GitSettings,
}

impl FederatedRepo {
    pub fn is_local(&self) -> bool {
        self.root.is_some()
    }
}

/// Репозитории всех машин. Второй список — предупреждения для журнала.
pub fn merge(serve: &ServeConfig, daemon: &DaemonConfig) -> (Vec<FederatedRepo>, Vec<String>) {
    let me = serve.me.ip.trim();
    let mut repos = Vec::new();
    let mut warnings = Vec::new();
    for entry in &serve.paths {
        let mut repo = FederatedRepo {
            alias: entry.alias.clone(),
            ip: entry.ip.clone(),
            port: entry.effective_port(),
            root: None,
            git: GitSettings::default(),
        };
        if entry.ip.trim() != me {
            repos.push(repo);
            continue;
        }
        // Как в карте оригинала, из записей с одним алиасом действует последняя.
        for path in &daemon.paths {
            if path.effective_alias() == entry.alias {
                repo.root = Some(home::canonical(path.path.as_str()));
                repo.git = git_settings(path.git, &path.git_path);
            }
        }
        if repo.is_local() {
            repos.push(repo);
        } else {
            warnings.push(format!(
                "serve.toml: репо '{}' помечен как локальный (ip={}), но в daemon.toml нет PathEntry с этим алиасом. Репо пропущен.",
                entry.alias, entry.ip
            ));
        }
    }
    (repos, warnings)
}

pub fn git_settings(is_enabled: Option<bool>, path: &Option<String>) -> GitSettings {
    let is_enabled = is_enabled == Some(true);
    GitSettings {
        is_enabled,
        path: if is_enabled { path.clone() } else { None },
    }
}

/// Предупреждения о `git_path` без `git = true`: такой путь не действует.
pub fn git_warnings(config: &DaemonConfig) -> Vec<String> {
    let mut warnings = Vec::new();
    for entry in &config.paths {
        if entry.git != Some(true) && entry.git_path.is_some() {
            warnings.push(format!(
                "config_watch: у {} задан git_path, но git не включён (нужно git = true) — путь игнорируется",
                entry.path
            ));
        }
    }
    warnings
}
