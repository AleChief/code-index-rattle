//! Граф вызовов, экспортные процедуры, обращения к объектам в коде.
//!
//! `graph` строит граф, `usages` — обращения, `terms` — слова процедур для поиска.

pub mod affected;
pub mod ballast;
pub mod code_usages;
pub mod factories;
pub mod facts;
pub mod forms;
pub mod graph;
pub mod layers;
pub mod local_factories;
pub mod meta_forms;
pub mod meta_tables;
pub mod module_constants;
pub mod module_variables;
pub mod modules;
pub mod names;
pub mod own;
pub mod platform_conventions;
pub mod platform_globals;
pub mod preprocessor;
pub mod query_usages;
pub mod receivers;
pub mod scan;
pub mod sources;
pub mod terms;
pub mod tokens;
pub mod type_args;
pub mod usages;
pub mod world;
pub mod xml_usages;

use ci_base::index::Index;
use ci_bsl_base::BslData;
use facts::Facts;
use graph::Linker;
use own::OwnReader;
use std::mem::take;
use world::World;

/// Дополняет `data` по файлам репозитория `index.root`. Вызывается в порядке:
/// `ci_bsl_meta`, `ci_bsl_parts`, `ci_bsl_graph`; каждый видит сделанное до него.
///
/// После правки те же функции пересчитывают только затронутые файлы: см. `ci_bsl`.
pub fn collect(index: &Index, data: &mut BslData) {
    let mut reader = OwnReader::new();
    for (at, info) in index.files.iter().enumerate() {
        if !sources::is_source(info) {
            continue;
        }
        let mut own = reader.read(index, at);
        data.files.push(own.file);
        data.procedures.append(&mut own.procedures);
        data.exported_procs.append(&mut own.exports);
        data.direct_edge_files.append(&mut own.direct);
        data.module_variable_users.append(&mut own.users);
        data.code_usages.append(&mut own.usages);
    }
    drop(reader);
    data.code_usages.append(&mut usages::xml_usages(index));
    link_all(index, data);
}

fn link_all(index: &Index, data: &mut BslData) {
    let mut facts = Facts::new(
        take(&mut data.files),
        take(&mut data.procedures),
        take(&mut data.exported_procs),
    );
    let mut graph = layers::edges(
        index,
        &facts,
        &data.modules,
        &data.subscriptions,
        &data.forms,
    );
    let mut counts = Vec::with_capacity(facts.files.len());
    {
        let world = World::new(&facts, &data.modules);
        let mut linker = Linker::new(index, &world);
        let (mut call, mut user) = (0, 0);
        for (number, file) in facts.files.iter().enumerate() {
            let direct = &data.direct_edge_files[call..call + file.direct];
            let users = &data.module_variable_users[user..user + file.users];
            let mut rows = linker.link(number, direct, users);
            counts.push(rows.len());
            graph.append(&mut rows);
            call += file.direct;
            user += file.users;
        }
    }
    let mut number = 0;
    for count in counts {
        facts.files[number].edges = count;
        number += 1;
    }
    data.call_graph = graph;
    data.files = facts.files;
    data.procedures = facts.procedures;
    data.exported_procs = facts.exports;
}
