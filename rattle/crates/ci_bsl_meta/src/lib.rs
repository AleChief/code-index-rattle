//! Объекты конфигурации 1С, модули, состав объектов, связи данных.
//!
//! Таблицы и порядок фаз — как в `crates/bsl-extension/src/index_extras` оригинала.
//! Общие функции путей для соседних крейтов — в [`common`], обход — в [`scan`].

pub mod common;
pub mod configuration;
mod configurator;
pub mod dump_info;
pub mod edt;
mod edt_layer;
pub mod exclude;
pub mod externals;
pub mod files;
pub mod harvest;
pub mod header;
pub mod links;
pub mod mdo_header;
pub mod mdo_links;
pub mod mdo_xml;
pub mod modules;
pub mod object_links;
pub mod object_xml;
pub mod paths;
pub mod scan;
pub mod structure;
mod tables;
pub mod templates;
pub mod uuids;

use ci_base::index::Index;
use ci_bsl_base::BslData;

/// Дополняет `data` по файлам репозитория `index.root`. Вызывается в порядке:
/// `ci_bsl_meta`, `ci_bsl_parts`, `ci_bsl_graph`; каждый видит сделанное до него.
pub fn collect(index: &Index, data: &mut BslData) {
    collect_from(&files::Repo::open(index.root.as_str()), index, data);
}

/// То же для уже открытого репозитория: он запоминает места, которых обход не видит.
pub fn collect_from(repo: &files::Repo, index: &Index, data: &mut BslData) {
    let scan = scan::RepoScan::build(repo);
    let srcs = edt::srcs_for_full(repo, &scan.edt_roots);
    if srcs.is_empty() {
        configurator::collect(repo, index, &scan, data);
    } else {
        edt_layer::collect(repo, index, &srcs, data);
    }
}
