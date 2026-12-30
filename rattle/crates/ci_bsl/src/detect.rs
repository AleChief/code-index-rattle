//! Когда репозиторий — выгрузка 1С. Соответствует `BslLanguageProcessor::detects`.

use ci_base::index::Index;
use ci_bsl_meta::edt;
use ci_bsl_meta::files::Repo;
use ci_bsl_meta::paths::join;

const MARKER: &str = "Configuration.xml";

/// Есть ли в папке обычный файл `Configuration.xml`: ссылка не считается, регистр важен.
fn has_marker(repo: &Repo, dir: &str) -> bool {
    for entry in repo.list(dir).unwrap_or_default() {
        if entry.is_file && entry.name == MARKER {
            return true;
        }
    }
    false
}

fn folders(repo: &Repo, dir: &str) -> Vec<String> {
    let mut out = Vec::new();
    for entry in repo.list(dir).unwrap_or_default() {
        if entry.is_dir && !repo.is_excluded(entry.name.as_str()) {
            out.push(join(dir, entry.name.as_str()));
        }
    }
    out
}

/// Выгрузка Конфигуратора (`Configuration.xml` в корне или до двух папок вглубь) либо
/// проект EDT. Глубже не ищется: там лежат чужие примеры и тестовые данные.
pub fn is_configuration(index: &Index) -> bool {
    let repo = Repo::open(index.root.as_str());
    if repo.is_file(MARKER) || !edt::detect_srcs(&repo).is_empty() {
        return true;
    }
    for dir in folders(&repo, "") {
        if has_marker(&repo, dir.as_str()) {
            return true;
        }
        for inner in folders(&repo, dir.as_str()) {
            if has_marker(&repo, inner.as_str()) {
                return true;
            }
        }
    }
    false
}

/// Строить ли данные 1С и показывать ли её инструменты. `language` — язык репозитория из
/// настроек, а если он не задан, то из `ci_index::detect_language`.
///
/// Язык решает и в смешанном репозитории: с `Cargo.toml` в корне и конфигурацией в папке
/// `base` это Rust, пока в настройках не указано `language = "bsl"`. А с заданным языком
/// bsl `Configuration.xml` не нужен: так подключают выгрузки обработок.
pub fn applies(index: &Index, language: Option<&str>) -> bool {
    match language {
        Some(language) => language == "bsl",
        None => is_configuration(index),
    }
}
