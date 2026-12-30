//! Порядок связей проекта EDT.
//!
//! Все связи объекта EDT лежат в одном `.mdo`, и оригинал пишет их подряд: состав
//! (подсистема, план обмена, опция), за ним реквизиты. В порте реквизиты собирает
//! `ci_bsl_meta`, а состав — `ci_bsl_parts`, поэтому части нужно соединить. От порядка
//! зависит, какие связи попадут в ответ, урезанный по `limit`.

use ci_bsl_base::{BslData, DataLink};
use std::collections::HashMap;

/// Место объекта в обходе; у повторов из второго проекта — не раньше предыдущей связи.
fn place(places: &HashMap<String, usize>, link: &DataLink, previous: usize) -> usize {
    match places.get(link.from_object.as_str()) {
        Some(place) if *place > previous => *place,
        _ => previous,
    }
}

/// `own` — число связей от `ci_bsl_meta`, они стоят первыми.
pub fn join_links(data: &mut BslData, own: usize) {
    let mut places: HashMap<String, usize> = HashMap::new();
    let mut at = 0;
    for object in &data.objects {
        if !places.contains_key(object.full_name.as_str()) {
            places.insert(object.full_name.clone(), at);
        }
        at += 1;
    }
    let mut attributes = Vec::new();
    let mut contents = Vec::new();
    let mut rest = Vec::new();
    let mut at = 0;
    for link in std::mem::take(&mut data.data_links) {
        if at < own {
            attributes.push(link);
        } else if link.link_kind == "dcs_query" {
            // Запросы схем компоновки оригинал пишет после всех объектов.
            rest.push(link);
        } else {
            contents.push(link);
        }
        at += 1;
    }
    let mut attributes = attributes.into_iter().peekable();
    let mut reached = 0;
    let mut passed = 0;
    for link in contents {
        reached = place(&places, &link, reached);
        while let Some(attribute) = attributes.peek() {
            passed = place(&places, attribute, passed);
            if passed >= reached {
                break;
            }
            data.data_links.extend(attributes.next());
        }
        data.data_links.push(link);
    }
    data.data_links.extend(attributes);
    data.data_links.append(&mut rest);
}
