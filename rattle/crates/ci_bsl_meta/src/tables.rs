//! Запись в таблицы с уникальными ключами оригинала.

use crate::links::Edge;
use ci_bsl_base::{BslData, DataLink, MetadataModule, MetadataObject, key};
use std::collections::{BTreeMap, BTreeSet};

/// Ключи уже записанных строк.
#[derive(Debug, Default)]
pub struct Tables {
    /// Полное имя объекта → номер строки.
    objects: BTreeMap<String, usize>,
    /// Откуда, путь, куда.
    links: BTreeSet<(String, String, String)>,
    /// Полное имя модуля и область → номер строки.
    modules: BTreeMap<(String, String), usize>,
}

impl Tables {
    /// Перечень объектов: побеждает первая запись с этим полным именем.
    pub fn add_object(&mut self, data: &mut BslData, row: MetadataObject) {
        if !self.objects.contains_key(row.full_name.as_str()) {
            self.objects
                .insert(row.full_name.clone(), data.objects.len());
            data.objects.push(row);
        }
    }

    pub fn object<'a>(
        &self,
        data: &'a mut BslData,
        full_name: &str,
    ) -> Option<&'a mut MetadataObject> {
        match self.objects.get(full_name) {
            Some(&at) => data.objects.get_mut(at),
            None => None,
        }
    }

    /// Связь данных: вид в ключ не входит, побеждает первая запись.
    pub fn add_link(
        &mut self,
        data: &mut BslData,
        from_object: &str,
        to_object: &str,
        edge: &Edge,
    ) {
        let known = !self.links.insert((
            from_object.to_string(),
            edge.from_path.clone(),
            to_object.to_string(),
        ));
        if known {
            return;
        }
        data.data_links.push(DataLink {
            from_object: from_object.to_string(),
            from_path: edge.from_path.clone(),
            to_object: to_object.to_string(),
            link_kind: edge.link_kind.to_string(),
            is_composite: edge.is_composite,
            is_universal: edge.is_universal,
            to_object_key: key(to_object),
        });
    }

    /// Модуль: повтор имени в той же области обновляет строку на её месте.
    pub fn put_module(&mut self, data: &mut BslData, row: MetadataModule) {
        let area = row.extension_name.clone().unwrap_or_default();
        let place = (row.full_name.clone(), area);
        match self.modules.get(&place) {
            Some(&at) => {
                if let Some(old) = data.modules.get_mut(at) {
                    *old = row;
                }
            }
            None => {
                self.modules.insert(place, data.modules.len());
                data.modules.push(row);
            }
        }
    }
}
