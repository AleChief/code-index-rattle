//! Запись строк с правилом `INSERT OR IGNORE`: первая запись с ключом остаётся.

use ci_bsl_base::{BslData, DataLink};
use std::collections::HashSet;

/// Ключи уже записанных связей данных, в том числе записанных до этого крейта.
pub struct Links {
    seen: HashSet<(String, String, String)>,
}

fn key_of(row: &DataLink) -> (String, String, String) {
    (
        row.from_object.clone(),
        row.from_path.clone(),
        row.to_object.clone(),
    )
}

impl Links {
    pub fn new(data: &BslData) -> Links {
        let mut seen: HashSet<(String, String, String)> = HashSet::new();
        for row in &data.data_links {
            seen.insert(key_of(row));
        }
        Links { seen }
    }

    pub fn push(&mut self, row: DataLink, data: &mut BslData) {
        if self.seen.insert(key_of(&row)) {
            data.data_links.push(row);
        }
    }
}
