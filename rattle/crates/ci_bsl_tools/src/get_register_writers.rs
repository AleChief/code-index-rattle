//! `get_register_writers` — документы, пишущие в регистр, и регистры, в которые
//! пишет документ, по составу движений.

use crate::BslRepo;
use crate::cap::wrap_with_meta;
use crate::common::{mark_object_found, object_value, resolve_object};
use crate::get_object_profile::increment;
use crate::get_object_structure::failure;
use crate::json::{count, object, set, text, texts};
use crate::names::{by_bytes, normalize_object_ref};
use ci_bsl_store::Tables;
use ci_json::Json;
use ci_tools::Limits;
use ci_tools::page::{PageInfo, requested_offset, slice};

/// Предел имён на сторону.
const CAP: usize = 500;

/// Другой конец рёбер движений: `writers` — кто пишет в `name`, иначе — куда пишет он.
fn recorders(data: &Tables, name: &str, writers: bool, offset: usize) -> (Vec<String>, bool) {
    let mut out: Vec<String> = Vec::new();
    for link in data.data_links() {
        if link.link_kind != "recorder" {
            continue;
        }
        let (own, other) = if writers {
            (link.to_object.as_str(), &link.from_object)
        } else {
            (link.from_object.as_str(), &link.to_object)
        };
        if own == name {
            out.push(other.clone());
        }
    }
    out.sort_by(|a, b| by_bytes(a.as_str(), b.as_str()));
    out.dedup();
    let page = slice(&mut out, offset, CAP);
    (out, page.has_more)
}

fn count_by_type(names: &[String]) -> Json {
    let mut out = object(Vec::new());
    for name in names {
        let kind = match name.split_once('.') {
            Some((kind, _)) => kind,
            None => name.as_str(),
        };
        increment(&mut out, kind);
    }
    out
}

pub fn run(repo: &BslRepo, args: &Json, limits: &Limits) -> Json {
    let asked = match object_value(args, "object") {
        Some(value) => normalize_object_ref(value),
        None => return failure("missing required parameter 'object' (string)"),
    };
    let (name, found) = resolve_object(repo.data, asked.as_str());
    // Смещение действует в каждой стороне отдельно, как и предел имён.
    let offset = requested_offset(args);
    let (writers, writers_cut) = recorders(repo.data, name.as_str(), true, offset);
    let (writes_to, writes_cut) = recorders(repo.data, name.as_str(), false, offset);
    let mut result = object(vec![
        ("object", text(name.as_str())),
        ("writers", texts(&writers)),
        ("writers_count", count(writers.len())),
        ("writers_count_by_type", count_by_type(&writers)),
        ("writers_truncated", Json::Bool(writers_cut)),
        ("writes_to", texts(&writes_to)),
        ("writes_to_count", count(writes_to.len())),
        ("writes_to_count_by_type", count_by_type(&writes_to)),
        ("writes_to_truncated", Json::Bool(writes_cut)),
    ]);
    let shown = writers.len().max(writes_to.len());
    let page = PageInfo::open(offset, shown, writers_cut || writes_cut);
    crate::pages::put(&page, &mut result);
    let empty = shown == 0 && offset == 0;
    if let Some(hint) = mark_object_found(repo.data, &mut result, name.as_str(), found, empty) {
        set(&mut result, "hint", Json::String(hint));
    }
    wrap_with_meta("get_register_writers", result, Vec::new(), limits)
}
