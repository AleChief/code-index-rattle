//! Формы, подписки, права ролей, схемы компоновки и связи объектов.
//!
//! Обе разновидности выгрузки. У Конфигуратора каждая таблица собирается своим
//! проходом по областям (`Configuration.xml`), у EDT подписки, связи и макеты
//! лежат в одном `.mdo` объекта и читаются за один обход.

pub mod dcs;
mod dcs_store;
pub mod edt;
pub mod events;
pub mod forms;
pub use ci_bsl_base::nfc;
pub mod paths;
pub mod query;
pub mod refs;
pub mod roles;
pub mod scan;
mod store;
pub mod subscriptions;
pub mod tags;
pub mod templates;
pub mod types;

pub use dcs_store::{MAX_SCHEMA_BYTES, split_template_name};

use ci_base::index::Index;
use ci_bsl_base::{BslData, MetadataObject};
use ci_bsl_meta::files::Repo;
use scan::Scan;
use store::Links;

/// Записал ли паспорта макетов тот, кто собирал перечень объектов.
fn has_templates(data: &BslData) -> bool {
    data.objects
        .iter()
        .any(|object: &MetadataObject| object.meta_type.as_str() == "Template")
}

/// Дополняет `data` по файлам репозитория `index.root`. Вызывается в порядке:
/// `ci_bsl_meta`, `ci_bsl_parts`, `ci_bsl_graph`; каждый видит сделанное до него.
///
/// Схемы компоновки ищутся по перечню объектов: у макета объекта нужен паспорт.
/// Если паспортов в перечне нет, они дописываются здесь.
pub fn collect(index: &Index, data: &mut BslData) {
    collect_from(&Repo::open(index.root.as_str()), index, data);
}

/// Связи внешних обработок оригинал пишет после связей конфигурации. От порядка зависит,
/// какие связи попадут в ответ, урезанный по `limit`.
fn externals_last(data: &mut BslData) {
    let mut own = Vec::with_capacity(data.data_links.len());
    let mut external = Vec::new();
    for link in std::mem::take(&mut data.data_links) {
        let from = link.from_object.as_str();
        if from.starts_with("ExternalReport.") || from.starts_with("ExternalDataProcessor.") {
            external.push(link);
        } else {
            own.push(link);
        }
    }
    own.append(&mut external);
    data.data_links = own;
}

/// То же для уже открытого репозитория: он запоминает места, которых обход не видит.
pub fn collect_from(repo: &Repo, index: &Index, data: &mut BslData) {
    let scan = Scan::build(repo);
    let sources = scan.edt_sources();
    let mut links = Links::new(data);
    let ready = has_templates(data);
    if let Some(primary) = sources.first() {
        let (kept, rows) = edt::collect(&sources, &scan, links, data);
        links = kept;
        if !ready {
            templates::store(rows, index, data);
        }
        forms::collect_edt(primary.as_str(), &scan, data);
        roles::collect_edt(&sources, &scan, data);
    } else {
        refs::collect(&scan, &mut links, data);
        externals_last(data);
        roles::collect(&scan, data);
        if !ready {
            templates::store(templates::collect(&scan), index, data);
        }
        forms::collect(&scan, data);
        subscriptions::collect(&scan, data);
    }
    dcs_store::collect(&sources, &scan, &mut links, data);
}
