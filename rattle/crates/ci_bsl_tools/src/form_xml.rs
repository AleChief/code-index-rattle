//! Привязки событий из описания управляемой формы (`Form.xml`).

use ci_xml::{Event, Reader, local_name};

/// Обработчик события формы или её элемента; имя события — как в файле.
#[derive(Debug, Clone, PartialEq)]
pub struct FormEvent {
    pub event: String,
    pub handler: String,
    pub element: Option<String>,
}

/// Открытый тег: местное имя и имя элемента формы, если тег его объявляет.
struct Open {
    local: String,
    owner: Option<String>,
}

struct Scan {
    open: Vec<Open>,
    event: Option<String>,
    text: String,
    found: Vec<FormEvent>,
}

/// События формы. `None` — XML повреждён. Команды формы сюда не входят,
/// блок `BaseForm` расширений пропускается.
pub fn form_events(content: &str) -> Option<Vec<FormEvent>> {
    let mut reader = Reader::new(content);
    let mut scan = Scan {
        open: Vec::new(),
        event: None,
        text: String::new(),
        found: Vec::new(),
    };
    loop {
        match reader.next() {
            Ok(Event::Start { name, .. }) => {
                if name.starts_with('<') {
                    return None;
                }
                let local = local_name(name.as_str()).to_string();
                if local == "BaseForm" {
                    if reader.read_to_end(name.as_str()).is_err() {
                        return None;
                    }
                    continue;
                }
                open_tag(&mut scan, local, &reader);
            }
            Ok(Event::Empty { name, .. }) => {
                if name.starts_with('<') {
                    return None;
                }
                scan.event = None;
                scan.text.clear();
            }
            Ok(Event::End { name }) => close_tag(&mut scan, local_name(name.as_str())),
            Ok(Event::Text(text)) => {
                let inside = match scan.open.last() {
                    Some(tag) => tag.local == "Event" || tag.local == "Action",
                    None => false,
                };
                if inside {
                    scan.text.push_str(text.as_str());
                }
            }
            Ok(Event::Eof) => {
                return if scan.open.is_empty() {
                    Some(scan.found)
                } else {
                    None
                };
            }
            Ok(_) => {}
            Err(_) => return None,
        }
    }
}

fn open_tag(scan: &mut Scan, local: String, reader: &Reader) {
    let mut name = None;
    for attribute in reader.attributes_unchecked() {
        if local_name(attribute.name.as_str()) == "name" {
            name = Some(attribute.value);
        }
    }
    let mut owner = None;
    if local == "Event" {
        scan.event = name;
    } else if local != "Command" {
        owner = match name {
            Some(value) if !value.is_empty() => Some(value),
            _ => None,
        };
    }
    scan.open.push(Open { local, owner });
}

fn close_tag(scan: &mut Scan, local: &str) {
    if local == "Event" {
        let handler = scan.text.trim().to_string();
        if let Some(event) = scan.event.take() {
            if !handler.is_empty() && !event.is_empty() {
                let element = owner_of(&scan.open);
                scan.found.push(FormEvent {
                    event,
                    handler,
                    element,
                });
            }
        }
    }
    scan.text.clear();
    scan.open.pop();
}

/// Ближайший открытый тег с именем элемента; `None` — сама форма.
fn owner_of(open: &[Open]) -> Option<String> {
    let mut at = open.len();
    while at > 0 {
        at -= 1;
        if open[at].owner.is_some() {
            return open[at].owner.clone();
        }
    }
    None
}
