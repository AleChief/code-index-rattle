//! Один обход репозитория: файлы выгрузки по назначению.

use crate::common::{compare_areas, is_form_content};
use crate::externals::{is_loose_folder, is_unpacked_area};
use crate::files::Repo;
use crate::{edt, paths};
use ci_base::form_bin::{is_bsl_module, is_form_bin};
use std::collections::BTreeSet;

/// Пути найденных файлов. Файл может попасть в несколько списков.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RepoScan {
    /// Области Конфигуратора — папки с `Configuration.xml`, основа первой.
    pub sub_roots: Vec<String>,
    sub_root_set: BTreeSet<String>,
    /// Описания объектов: `<область>/<Папка вида>/<Имя>.xml`.
    pub root_xmls: Vec<String>,
    /// Описания подсистем — XML прямо в папке `Subsystems` любой глубины.
    pub nested_subsystems: Vec<String>,
    /// `<область>/ExchangePlans/<Имя>/Ext/Content.xml`.
    pub exchange_content: Vec<String>,
    pub defined_types: Vec<String>,
    pub functional_options: Vec<String>,
    /// Все `Rights.xml`.
    pub rights_files: Vec<String>,
    /// Содержимое форм: `Form.xml` управляемых, без метаданных формы по имени `Form`, и
    /// `Form.bin` обычных.
    pub form_xmls: Vec<String>,
    /// `Forms/<Имя>.xml` — метаданные форм.
    pub form_descriptors: Vec<String>,
    pub event_sub_xmls: Vec<String>,
    /// `Templates/<Имя>.xml` — описания макетов.
    pub template_descriptors: Vec<String>,
    pub bsl_files: Vec<String>,
    /// XML вне папок видов: среди них описания внешних обработок.
    pub loose_xmls: Vec<String>,
    /// Папки `src` проектов EDT любой глубины.
    pub edt_roots: Vec<String>,
    /// `Form.form` проектов EDT.
    pub edt_forms: Vec<String>,
}

/// `<область>/ExchangePlans/<Имя>/Ext/Content.xml`.
fn is_exchange_content(path: &str, areas: &BTreeSet<String>) -> Option<bool> {
    let ext = paths::parent(path)?;
    if paths::file_name(ext)? != "Ext" {
        return None;
    }
    let plans = paths::parent(paths::parent(ext)?)?;
    if paths::file_name(plans)? != "ExchangePlans" {
        return None;
    }
    Some(areas.contains(paths::parent(plans)?))
}

impl RepoScan {
    pub fn build(repo: &Repo) -> RepoScan {
        let mut scan = RepoScan::default();
        let mut xmls: Vec<String> = Vec::new();
        for path in repo.walk("", false) {
            match paths::file_name(path.as_str()) {
                Some("Configuration.xml") => {
                    if let Some(dir) = paths::parent(path.as_str()) {
                        if !is_unpacked_area(repo, dir) {
                            scan.sub_roots.push(dir.to_string());
                        }
                    }
                    continue;
                }
                Some("Configuration.mdo") => {
                    if let Some(src) = edt::marker_root(path.as_str()) {
                        scan.edt_roots.push(src.to_string());
                    }
                    continue;
                }
                Some("Form.form") => {
                    scan.edt_forms.push(path);
                    continue;
                }
                _ => {}
            }
            let extension = paths::extension(path.as_str()).unwrap_or("");
            if extension.eq_ignore_ascii_case("xml") {
                xmls.push(path);
            } else if is_bsl_module(path.as_str()) {
                // Обычная форма описана тем же файлом, где лежит её модуль.
                if is_form_bin(path.as_str()) {
                    scan.form_xmls.push(path.clone());
                }
                scan.bsl_files.push(path);
            }
        }
        scan.sub_roots
            .sort_by(|a: &String, b: &String| compare_areas(a.as_str(), b.as_str()));
        for root in &scan.sub_roots {
            scan.sub_root_set.insert(root.clone());
        }
        for path in xmls {
            scan.sort_xml(path);
        }
        scan
    }

    fn sort_xml(&mut self, path: String) {
        let folder = paths::parent_name(path.as_str()).unwrap_or("").to_string();
        let mut in_type_folder = false;
        if let Some(dir) = paths::parent(path.as_str()) {
            if let Some(area) = paths::parent(dir) {
                in_type_folder = self.sub_root_set.contains(area);
            }
        }
        match paths::file_name(path.as_str()) {
            Some("ConfigDumpInfo.xml") => return,
            Some("Form.xml") if is_form_content(path.as_str()) => self.form_xmls.push(path.clone()),
            Some("Rights.xml") => self.rights_files.push(path.clone()),
            Some("Content.xml") => {
                if is_exchange_content(path.as_str(), &self.sub_root_set) == Some(true) {
                    self.exchange_content.push(path.clone());
                }
            }
            _ => {}
        }
        match folder.as_str() {
            "Subsystems" => self.nested_subsystems.push(path.clone()),
            "Forms" => self.form_descriptors.push(path.clone()),
            "Templates" => self.template_descriptors.push(path.clone()),
            "EventSubscriptions" => {
                if in_type_folder || paths::depth(path.as_str()) <= 4 {
                    self.event_sub_xmls.push(path.clone());
                }
            }
            "DefinedTypes" if in_type_folder => self.defined_types.push(path.clone()),
            "FunctionalOptions" if in_type_folder => self.functional_options.push(path.clone()),
            folder if is_loose_folder(folder) => self.loose_xmls.push(path.clone()),
            _ => {}
        }
        if in_type_folder {
            self.root_xmls.push(path);
        }
    }

    /// Ближайшая к файлу область. `None` — файл лежит вне выгрузок.
    pub fn sub_root_of<'a>(&self, path: &'a str) -> Option<&'a str> {
        let mut current = paths::parent(path);
        while let Some(dir) = current {
            if self.sub_root_set.contains(dir) {
                return Some(dir);
            }
            current = paths::parent(dir);
        }
        None
    }
}
