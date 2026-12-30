//! Слова процедур двух видов: посчитанные по имени и комментарию (подпись `mech:…`) и
//! полученные от модели командой `enrich`.
//!
//! Правило оригинала: переиндексация, полная и частичная, заменяет только строки `mech:…`.
//! Слова от модели переживают правку процедуры и уходят, когда самой процедуры не стало:
//! иначе `search_terms` находил бы то, чего в коде нет.

use ci_base::index::Index;
use ci_bsl_base::{Name, ProcedureTerms};
use std::collections::{HashMap, HashSet};

/// Слова от модели встают на место посчитанных, лишние — в конец.
pub fn join(counted: Vec<ProcedureTerms>, enriched: &[ProcedureTerms]) -> Vec<ProcedureTerms> {
    let mut out = counted;
    if enriched.is_empty() {
        return out;
    }
    let mut places: HashMap<Name, usize> = HashMap::new();
    let mut at = 0;
    for row in &out {
        places.insert(row.proc_key.clone(), at);
        at += 1;
    }
    for row in enriched {
        match places.get(&row.proc_key) {
            Some(place) => out[*place] = row.clone(),
            None => {
                places.insert(row.proc_key.clone(), out.len());
                out.push(row.clone());
            }
        }
    }
    out
}

/// Строки тех процедур, которые есть в `index`.
pub fn alive(index: &Index, rows: Vec<ProcedureTerms>) -> Vec<ProcedureTerms> {
    let mut known: HashMap<String, HashSet<String>> = HashMap::new();
    let mut out = Vec::new();
    for row in rows {
        let is_alive = match row.proc_key.as_str().rsplit_once("::") {
            Some((path, name)) => {
                if !known.contains_key(path) {
                    known.insert(path.to_string(), names_of(index, path));
                }
                known.get(path).is_some_and(|names| names.contains(name))
            }
            None => false,
        };
        if is_alive {
            out.push(row);
        }
    }
    out
}

/// Имена процедур файла; у файла, которого в индексе нет, их нет.
fn names_of(index: &Index, path: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    if let Some(at) = index.find(path) {
        for function in &index.rows(at).functions {
            out.insert(function.name.to_string());
        }
    }
    out
}

/// Для каждой ли процедуры из `own` есть строка в `written`.
pub fn covers(written: &[ProcedureTerms], own: &[ProcedureTerms]) -> bool {
    let mut known: HashMap<Name, ()> = HashMap::new();
    for row in written {
        known.insert(row.proc_key.clone(), ());
    }
    for row in own {
        if !known.contains_key(&row.proc_key) {
            return false;
        }
    }
    true
}

/// Строки `written`, которых нет в `own` или которые там другие.
pub fn missing(own: &[ProcedureTerms], written: Vec<ProcedureTerms>) -> Vec<ProcedureTerms> {
    let mut known: HashMap<Name, usize> = HashMap::new();
    for (at, row) in own.iter().enumerate() {
        known.insert(row.proc_key.clone(), at);
    }
    let mut out = Vec::new();
    for row in written {
        let is_known = match known.get(&row.proc_key) {
            Some(at) => own[*at] == row,
            None => false,
        };
        if !is_known {
            out.push(row);
        }
    }
    out
}
