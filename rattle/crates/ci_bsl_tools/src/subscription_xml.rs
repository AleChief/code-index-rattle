//! Имена событий подписок: перевод фильтра и исходное имя из описания.

use ci_bsl_parts::subscriptions::parse_subscription_xml;
use ci_xml::{Event, Reader, local_name};

use crate::names::name_key;

/// Английские имена событий подписок и русские, под которыми их показывает конфигуратор.
const EVENT_NAMES: [(&str, &str); 22] = [
    ("BeforeWrite", "ПередЗаписью"),
    ("OnWrite", "ПриЗаписи"),
    ("AfterWrite", "ПослеЗаписи"),
    ("BeforeDelete", "ПередУдалением"),
    ("OnCopy", "ПриКопировании"),
    ("Filling", "ОбработкаЗаполнения"),
    ("FillCheckProcessing", "ОбработкаПроверкиЗаполнения"),
    ("Posting", "ОбработкаПроведения"),
    ("UndoPosting", "ОбработкаУдаленияПроведения"),
    ("OnSetNewNumber", "ПриУстановкеНовогоНомера"),
    ("OnSetNewCode", "ПриУстановкеНовогоКода"),
    ("FormGetProcessing", "ОбработкаПолученияФормы"),
    (
        "PresentationGetProcessing",
        "ОбработкаПолученияПредставления",
    ),
    (
        "PresentationFieldsGetProcessing",
        "ОбработкаПолученияПолейПредставления",
    ),
    ("OnSendDataToMaster", "ПриОтправкеДанныхГлавному"),
    ("OnSendDataToSlave", "ПриОтправкеДанныхПодчиненному"),
    ("OnSendNodeDataToSlave", "ПриОтправкеДанныхУзлаПодчиненному"),
    ("OnReceiveDataFromMaster", "ПриПолученииДанныхОтГлавного"),
    ("OnReceiveDataFromSlave", "ПриПолученииДанныхОтПодчиненного"),
    ("BeforeDeleteAtServer", "ПередУдалениемНаСервере"),
    ("ChoiceDataGetProcessing", "ОбработкаПолученияДанныхВыбора"),
    ("OnCopyAtServer", "ПриКопированииНаСервере"),
];

/// Английское имя события из фильтра — в любом регистре; прочее как есть.
pub fn event_filter_to_russian(event: &str) -> &str {
    for (english, russian) in EVENT_NAMES.iter() {
        if english.eq_ignore_ascii_case(event) {
            return *russian;
        }
    }
    event
}

/// Последний непустой `<Event>` внутри `<Properties>` подписки.
fn raw_event(content: &str) -> Option<String> {
    let mut reader = Reader::new(content);
    let mut open: Vec<String> = Vec::new();
    let mut inside = false;
    let mut value = String::new();
    let mut found = None;
    loop {
        match reader.next() {
            Ok(Event::Start { name, .. }) => {
                let local = local_name(name.as_str());
                if local == "EventSubscription" {
                    inside = true;
                }
                open.push(local.to_string());
            }
            Ok(Event::Text(part)) => {
                if inside && open.last().map(|tag: &String| tag.as_str()) == Some("Event") {
                    value.push_str(part.as_str());
                }
            }
            Ok(Event::End { name }) => {
                let tag = open.pop().unwrap_or_default();
                let trimmed = value.trim();
                if tag == "Event" && !trimmed.is_empty() && open.contains(&"Properties".to_string())
                {
                    found = Some(trimmed.to_string());
                }
                value.clear();
                if local_name(name.as_str()) == "EventSubscription" {
                    inside = false;
                }
            }
            Ok(Event::Empty { .. }) => value.clear(),
            Ok(Event::Eof) => return found,
            Ok(_) => {}
            Err(_) => return None,
        }
    }
}

/// Имя события, как оно записано в описании подписки `name`. `None`, если описание
/// не читается или относится не к этой подписке и событию.
pub fn event_xml(content: &str, name: &str, event: &str) -> Option<String> {
    let parsed = match parse_subscription_xml(content) {
        Ok(Some(parsed)) => parsed,
        _ => return None,
    };
    if parsed.event != event || name_key(parsed.name.as_str()) != name_key(name) {
        return None;
    }
    raw_event(content)
}
