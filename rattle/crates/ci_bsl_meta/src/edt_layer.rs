//! Таблицы по проектам 1C:EDT.

use crate::common::{meta_type_of, subsystem_full_name};
use crate::files::Repo;
use crate::harvest::{damaged_file, damaged_read};
use crate::header::labels_json;
use crate::tables::Tables;
use crate::{mdo_header, mdo_links, mdo_xml, modules, paths, templates};
use ci_base::index::Index;
use ci_bsl_base::nfc::nfc;
use ci_bsl_base::{BslData, MetadataObject};

pub fn collect(repo: &Repo, index: &Index, srcs: &[String], data: &mut BslData) {
    let mut tables = Tables::default();
    for src in srcs {
        // Состав проекта - это его папки, а по описанию видно, расширение ли он.
        let root = paths::join(src.as_str(), "Configuration/Configuration.mdo");
        data.parse_issues
            .extend(damaged_file(repo, root.as_str(), "Configuration"));
        for type_dir in sub_dirs(repo, src.as_str()) {
            if paths::file_name(type_dir.as_str()) == Some("Configuration") {
                continue;
            }
            // Вложенные подсистемы докладываются в очередь по ходу обхода;
            // следующий объект берётся с конца.
            let mut queue = sub_dirs(repo, type_dir.as_str());
            while let Some(dir) = queue.pop() {
                queue.extend(sub_dirs(
                    repo,
                    paths::join(dir.as_str(), "Subsystems").as_str(),
                ));
                add_object(
                    repo,
                    index,
                    type_dir.as_str(),
                    dir.as_str(),
                    &mut tables,
                    data,
                );
            }
        }
    }
    for row in modules::edt_rows(repo, srcs) {
        tables.put_module(data, row);
    }
}

/// Папки внутри `dir`, в том числе по символическим ссылкам.
fn sub_dirs(repo: &Repo, dir: &str) -> Vec<String> {
    let mut dirs: Vec<String> = Vec::new();
    for entry in repo.list(dir).unwrap_or_default() {
        let path = paths::join(dir, entry.name.as_str());
        if entry.is_dir || (!entry.is_file && repo.is_dir(path.as_str())) {
            dirs.push(path);
        }
    }
    dirs
}

/// Объект из `<Папка вида>/<Имя>/<Имя>.mdo` со всем, что в нём описано.
fn add_object(
    repo: &Repo,
    index: &Index,
    type_dir: &str,
    dir: &str,
    tables: &mut Tables,
    data: &mut BslData,
) -> Option<()> {
    let folder = paths::file_name(dir)?;
    let mdo = paths::join(dir, format!("{folder}.mdo").as_str());
    if !repo.is_file(mdo.as_str()) {
        return None;
    }
    // Объект с нечитаемой шапкой в перечень не попадает, поэтому имя берётся по папке.
    let kind = paths::file_name(type_dir).and_then(meta_type_of);
    let owner = match subsystem_full_name(type_dir, mdo.as_str()) {
        Some(full_name) if kind == Some("Subsystem") => full_name,
        _ => format!("{}.{}", kind.unwrap_or("Object"), nfc(folder)),
    };
    let read = repo.read(mdo.as_str());
    data.parse_issues
        .extend(damaged_read(mdo.as_str(), owner.as_str(), &read));
    let xml = read.ok()?;
    let header = mdo_header::parse(xml.as_str())?;
    let name = nfc(folder);
    let full_name = if header.meta_type == "Subsystem" {
        subsystem_full_name(type_dir, mdo.as_str())?
    } else {
        format!("{}.{}", header.meta_type, name)
    };
    let attributes_json = match mdo_xml::parse(xml.as_str()) {
        Ok(structure) if !structure.is_empty() => Some(structure.to_json().to_text()),
        _ => None,
    };
    tables.add_object(
        data,
        MetadataObject {
            full_name: full_name.clone(),
            meta_type: header.meta_type,
            name,
            synonym: header.synonym,
            attributes_json,
            synonyms_json: labels_json(&header.labels),
            sub_config: String::new(),
        },
    );
    for template in mdo_header::templates(xml.as_str()) {
        let row = templates::edt_row(repo, index, full_name.as_str(), dir, &template);
        tables.add_object(data, row);
    }
    for edge in mdo_links::parse(xml.as_str()).unwrap_or_default() {
        tables.add_link(data, full_name.as_str(), edge.to_object.as_str(), &edge);
    }
    Some(())
}
