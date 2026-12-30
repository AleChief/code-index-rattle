//! Один обход репозитория: корни областей выгрузки и файлы по видам
//! (`index_extras/scan.rs`).

use crate::paths;
use ci_base::form_bin::is_form_bin;
use ci_bsl_meta::externals::{is_loose_folder, is_unpacked_area};
use ci_bsl_meta::files::{Entry, Repo};
use std::cmp::Ordering;
use std::collections::BTreeSet;

pub struct Scan {
    pub root: String,
    /// Диск: пути у него от корня, а здесь полные.
    pub repo: Repo,
    /// Папки с `Configuration.xml`: основные области первыми, затем расширения.
    pub areas: Vec<String>,
    area_set: BTreeSet<String>,
    /// Описания подсистем: XML прямо в папке `Subsystems`.
    pub subsystems: Vec<String>,
    /// `ExchangePlans/<Имя>/Ext/Content.xml`.
    pub exchange_content: Vec<String>,
    pub defined_types: Vec<String>,
    pub functional_options: Vec<String>,
    pub rights: Vec<String>,
    pub forms: Vec<String>,
    pub event_subscriptions: Vec<String>,
    /// Описания макетов объектов: XML прямо в папке `Templates`.
    pub templates: Vec<String>,
    /// XML вне папок видов, пути от корня: среди них описания внешних обработок.
    pub loose: Vec<String>,
    /// Папки `src` проектов EDT на любой глубине.
    pub edt_roots: Vec<String>,
    pub edt_forms: Vec<String>,
}

/// Лежит ли область в папке `extensions` или `cfe`. Папки выше корня не в счёт.
pub fn in_extension_dir(root: &str, area: &str) -> bool {
    let inner = paths::strip_dir(area, root).unwrap_or(area);
    for part in inner.split('/') {
        if part.eq_ignore_ascii_case("extensions") || part.eq_ignore_ascii_case("cfe") {
            return true;
        }
    }
    false
}

/// Путь области от корня. У корня и у `base` он пуст: это не расширения.
pub fn extension_name(root: &str, area: &str) -> String {
    let name = match paths::strip_dir(area, root) {
        Some(inner) => inner.replace('\\', "/"),
        None => return String::new(),
    };
    if name == "base" { String::new() } else { name }
}

/// Основные области раньше расширений, сама основа (корень или `base`) первой,
/// дальше по пути.
fn compare_areas(root: &str, left: &str, right: &str) -> Ordering {
    let place = in_extension_dir(root, left).cmp(&in_extension_dir(root, right));
    if place != Ordering::Equal {
        return place;
    }
    let left_named = !extension_name(root, left).is_empty();
    let right_named = !extension_name(root, right).is_empty();
    let named = left_named.cmp(&right_named);
    if named != Ordering::Equal {
        return named;
    }
    paths::compare(left, right)
}

/// `<src>/Configuration/Configuration.mdo` → `<src>`.
fn edt_marker_root(path: &str) -> Option<&str> {
    let config = paths::parent(path)?;
    if paths::file_name(path) == "Configuration.mdo" && paths::file_name(config) == "Configuration"
    {
        return paths::parent(config);
    }
    None
}

/// Описание формы, а не её метаданные: у формы с именем `Form` рядом с папкой
/// лежит ещё и `Forms/Form.xml`.
fn is_form_content(path: &str) -> bool {
    match paths::parent_name(path) {
        "Forms" | "CommonForms" => false,
        _ => true,
    }
}

impl Scan {
    pub fn build(repo: &Repo) -> Scan {
        let mut scan = Scan {
            root: repo.root.clone(),
            repo: repo.clone(),
            areas: Vec::new(),
            area_set: BTreeSet::new(),
            subsystems: Vec::new(),
            exchange_content: Vec::new(),
            defined_types: Vec::new(),
            functional_options: Vec::new(),
            rights: Vec::new(),
            forms: Vec::new(),
            event_subscriptions: Vec::new(),
            templates: Vec::new(),
            loose: Vec::new(),
            edt_roots: Vec::new(),
            edt_forms: Vec::new(),
        };
        let mut xml: Vec<String> = Vec::new();
        for inner in repo.walk("", false) {
            let path = repo.full(inner.as_str());
            match paths::file_name(path.as_str()) {
                "Configuration.xml" => {
                    if let Some(area) = paths::parent(path.as_str()) {
                        let inner = paths::strip_dir(area, repo.root.as_str()).unwrap_or(area);
                        if !is_unpacked_area(repo, inner) {
                            scan.areas.push(area.to_string());
                            scan.area_set.insert(area.to_string());
                        }
                    }
                    continue;
                }
                "ConfigDumpInfo.xml" => continue,
                "Configuration.mdo" => {
                    if let Some(src) = edt_marker_root(path.as_str()) {
                        scan.edt_roots.push(src.to_string());
                    }
                }
                "Form.form" => scan.edt_forms.push(path.clone()),
                _ => {}
            }
            // Обычная форма описана тем же файлом, где лежит её модуль.
            if is_form_bin(inner.as_str()) {
                scan.forms.push(path.clone());
            }
            if let Some(extension) = paths::extension(path.as_str()) {
                if extension.eq_ignore_ascii_case("xml") {
                    xml.push(path);
                }
            }
        }
        let root = repo.root.as_str();
        scan.areas
            .sort_by(|a: &String, b: &String| compare_areas(root, a.as_str(), b.as_str()));
        for path in xml {
            scan.classify(path);
        }
        scan
    }

    pub fn is_area(&self, dir: &str) -> bool {
        self.area_set.contains(dir)
    }

    fn is_exchange_content(&self, path: &str) -> bool {
        if paths::parent_name(path) != "Ext" {
            return false;
        }
        let mut dir = path;
        for _ in 0..3 {
            dir = match paths::parent(dir) {
                Some(up) => up,
                None => return false,
            };
        }
        if paths::file_name(dir) != "ExchangePlans" {
            return false;
        }
        match paths::parent(dir) {
            Some(area) => self.is_area(area),
            None => false,
        }
    }

    fn classify(&mut self, path: String) {
        // Описание верхнего уровня: `<область>/<ПапкаВида>/<Имя>.xml`.
        let top = match paths::parent(path.as_str()) {
            Some(dir) => match paths::parent(dir) {
                Some(area) => self.is_area(area),
                None => false,
            },
            None => false,
        };
        match paths::file_name(path.as_str()) {
            "Form.xml" if is_form_content(path.as_str()) => self.forms.push(path.clone()),
            "Rights.xml" => self.rights.push(path.clone()),
            "Content.xml" if self.is_exchange_content(path.as_str()) => {
                self.exchange_content.push(path.clone())
            }
            _ => {}
        }
        let inner = paths::strip_dir(path.as_str(), self.root.as_str());
        let depth = paths::depth(inner.unwrap_or(path.as_str()));
        match paths::parent_name(path.as_str()) {
            "Subsystems" => self.subsystems.push(path),
            "Templates" => self.templates.push(path),
            "EventSubscriptions" if top || depth <= 4 => self.event_subscriptions.push(path),
            "DefinedTypes" if top => self.defined_types.push(path),
            "FunctionalOptions" if top => self.functional_options.push(path),
            folder if is_loose_folder(folder) => {
                let inner = inner.unwrap_or(path.as_str()).to_string();
                self.loose.push(inner);
            }
            _ => {}
        }
    }

    /// Место ближайшей к файлу области в `areas`.
    pub fn area_of(&self, path: &str) -> Option<usize> {
        let mut dir = paths::parent(path)?;
        loop {
            if self.is_area(dir) {
                let mut at = 0usize;
                for area in &self.areas {
                    if area.as_str() == dir {
                        return Some(at);
                    }
                    at += 1;
                }
            }
            if dir == self.root.as_str() {
                return None;
            }
            dir = paths::parent(dir)?;
        }
    }

    /// Корни проектов EDT: основа первой, затем расширения. Пусто, если маркера
    /// нет на глубине до четырёх сегментов: тогда это выгрузка Конфигуратора.
    pub fn edt_sources(&self) -> Vec<String> {
        let mut shallow = false;
        for src in &self.edt_roots {
            let marker = paths::join(src.as_str(), "Configuration/Configuration.mdo");
            let inner = paths::strip_dir(marker.as_str(), self.root.as_str());
            if let Some(inner) = inner {
                if paths::depth(inner) <= 4 {
                    shallow = true;
                }
            }
        }
        if !shallow {
            return Vec::new();
        }
        let mut keyed: Vec<(bool, usize, String)> = Vec::new();
        for src in &self.edt_roots {
            let extension = self.is_edt_extension(src.as_str())
                || in_extension_dir(self.root.as_str(), src.as_str());
            keyed.push((extension, paths::depth(src.as_str()), src.clone()));
        }
        keyed.sort_by(|a: &(bool, usize, String), b: &(bool, usize, String)| {
            let order = a.0.cmp(&b.0).then(a.1.cmp(&b.1));
            order.then(paths::compare(a.2.as_str(), b.2.as_str()))
        });
        let mut sources: Vec<String> = Vec::new();
        for (_, _, src) in keyed {
            sources.push(src);
        }
        sources
    }

    fn is_edt_extension(&self, src: &str) -> bool {
        match self.read_text(paths::join(src, "Configuration/Configuration.mdo").as_str()) {
            Ok(text) => {
                text.contains("<configurationExtensionPurpose") || text.contains("<namePrefix")
            }
            Err(_) => false,
        }
    }

    /// Путь от корня репозитория.
    pub fn inner<'a>(&self, path: &'a str) -> &'a str {
        paths::strip_dir(path, self.root.as_str()).unwrap_or(path)
    }

    /// Текст файла или причина, по которой его не удалось прочитать.
    pub fn read_text(&self, path: &str) -> Result<String, String> {
        self.repo.read(self.inner(path))
    }

    pub fn read_bytes(&self, path: &str) -> Result<Vec<u8>, String> {
        self.repo.bytes(self.inner(path))
    }

    pub fn is_file(&self, path: &str) -> bool {
        self.repo.is_file(self.inner(path))
    }

    pub fn is_dir(&self, path: &str) -> bool {
        self.repo.is_dir(self.inner(path))
    }

    pub fn size(&self, path: &str) -> Option<u64> {
        self.repo.size(self.inner(path))
    }

    /// Содержимое папки по возрастанию имён; у недоступной — пусто.
    pub fn list_dir(&self, path: &str) -> Vec<Entry> {
        self.repo.list(self.inner(path)).unwrap_or_default()
    }
}
