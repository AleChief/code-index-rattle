//! Права ролей: `Roles/<Имя>/Ext/Rights.xml` Конфигуратора и
//! `Roles/<Имя>/Rights.rights` EDT. Содержимое файлов одинаково.

use crate::nfc::nfc;
use crate::paths;
use crate::scan::Scan;
use crate::tags;
use ci_bsl_base::{BslData, MetadataParseIssue, RoleRight, RoleRightsDetail, RoleRightsFlags};
use ci_xml::{Event, Reader};
use std::collections::{HashMap, HashSet};

/// Слой признака неполного разбора; владелец — имя роли.
pub const ISSUE_RIGHTS: &str = "rights";

#[derive(Debug, Clone, PartialEq)]
pub struct Right {
    pub object_name: String,
    pub right_name: String,
    pub granted: bool,
    /// Есть ограничение на уровне записей.
    pub restricted: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct RoleAccess {
    pub set_for_new_objects: bool,
    pub set_for_attributes_by_default: bool,
    pub independent_rights_of_child_objects: bool,
    pub rights: Vec<Right>,
    /// Файл разобран не до конца: в `rights` только права до места ошибки.
    pub incomplete: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Field {
    None,
    ObjectName,
    RightName,
    Value,
    ForNewObjects,
    ForAttributes,
    Independent,
}

/// Состояние разбора. Глубина 0 — вне корневого тега.
struct Parser {
    access: RoleAccess,
    depth: usize,
    object_depth: usize,
    right_depth: usize,
    object: Option<String>,
    right: Option<String>,
    value: Option<String>,
    restricted: bool,
    field: Field,
    field_depth: usize,
    text: String,
}

fn is_yes(text: &str) -> bool {
    text == "true" || text == "1"
}

fn is_no(text: &str) -> bool {
    text == "false" || text == "0"
}

impl Parser {
    fn start(&mut self, local: &str) {
        self.depth += 1;
        let top = self.depth == 2;
        let in_object = self.object_depth != 0 && self.object_depth + 1 == self.depth;
        let in_right = self.right_depth != 0 && self.right_depth + 1 == self.depth;
        let mut field = Field::None;
        match local {
            "setForNewObjects" if top => field = Field::ForNewObjects,
            "setForAttributesByDefault" if top => field = Field::ForAttributes,
            "independentRightsOfChildObjects" if top => field = Field::Independent,
            "object" if top => {
                self.object_depth = self.depth;
                self.object = None;
            }
            "right" if in_object => {
                self.right_depth = self.depth;
                self.right = None;
                self.value = None;
                self.restricted = false;
            }
            "name" if in_right => field = Field::RightName,
            "name" if in_object => field = Field::ObjectName,
            "value" if in_right => field = Field::Value,
            "restrictionByCondition" if in_right => self.restricted = true,
            _ => {}
        }
        if field != Field::None {
            self.field = field;
            self.field_depth = self.depth;
        }
    }

    fn takes_text(&self) -> bool {
        self.field != Field::None && self.depth == self.field_depth
    }

    fn finish_field(&mut self) {
        let text = tags::trimmed(self.text.as_str());
        self.text.clear();
        match self.field {
            Field::ObjectName => {
                if !text.is_empty() {
                    self.object = Some(text);
                }
            }
            Field::RightName => {
                if !text.is_empty() {
                    self.right = Some(text);
                }
            }
            Field::Value => self.value = Some(text),
            Field::ForNewObjects => self.access.set_for_new_objects = is_yes(text.as_str()),
            Field::ForAttributes => {
                self.access.set_for_attributes_by_default = is_yes(text.as_str())
            }
            Field::Independent => {
                self.access.independent_rights_of_child_objects = is_yes(text.as_str())
            }
            Field::None => {}
        }
        self.field = Field::None;
    }

    fn end(&mut self) {
        if self.takes_text() {
            self.finish_field();
        }
        if self.right_depth != 0 && self.right_depth == self.depth {
            if let (Some(object), Some(right), Some(value)) =
                (&self.object, &self.right, &self.value)
            {
                let granted = is_yes(value.as_str());
                if granted || is_no(value.as_str()) {
                    self.access.rights.push(Right {
                        object_name: object.clone(),
                        right_name: right.clone(),
                        granted,
                        restricted: self.restricted,
                    });
                }
            }
            self.right_depth = 0;
        }
        if self.object_depth != 0 && self.object_depth == self.depth {
            self.object_depth = 0;
            self.object = None;
        }
        self.depth = self.depth.saturating_sub(1);
    }
}

/// Настройки роли и явные права. Ошибка разметки и оборванный файл не
/// отбрасывают прочитанное: оно возвращается с признаком `incomplete`.
pub fn parse_role_access(content: &str) -> RoleAccess {
    let mut reader = Reader::new(content);
    let mut parser = Parser {
        access: RoleAccess::default(),
        depth: 0,
        object_depth: 0,
        right_depth: 0,
        object: None,
        right: None,
        value: None,
        restricted: false,
        field: Field::None,
        field_depth: 0,
        text: String::new(),
    };
    loop {
        match reader.next() {
            Ok(Event::Start { name, .. }) => parser.start(tags::first_local(name.as_str())),
            Ok(Event::Text(part)) => {
                if parser.takes_text() {
                    parser.text.push_str(part.as_str());
                }
            }
            Ok(Event::End { .. }) => parser.end(),
            Ok(Event::Empty { name, .. }) => {
                let inside = parser.right_depth != 0 && parser.right_depth == parser.depth;
                if inside && tags::first_local(name.as_str()) == "restrictionByCondition" {
                    parser.restricted = true;
                }
            }
            Ok(Event::Eof) => {
                if parser.depth != 0 {
                    parser.access.incomplete = Some(format!(
                        "файл прав оборван: не закрыто элементов — {}, права после обрыва не прочитаны",
                        parser.depth
                    ));
                }
                return parser.access;
            }
            Ok(_) => {}
            Err(error) => {
                parser.access.incomplete = Some(format!(
                    "ошибка разметки на позиции {}: {}; права после ошибки не прочитаны",
                    reader.offset(),
                    error.message
                ));
                return parser.access;
            }
        }
    }
}

/// Уже записанные права: повтор роли в другой области добавляет только новое.
struct Rows {
    flags: HashMap<String, usize>,
    rights: HashSet<(String, String, String)>,
    details: HashSet<(String, String, String, bool)>,
}

/// Признак неполного разбора: новый вытесняет прежний того же файла и слоя,
/// `None` снимает его.
fn set_issue(path: &str, role: &str, message: Option<String>, data: &mut BslData) {
    data.parse_issues.retain(|issue: &MetadataParseIssue| {
        issue.path.as_str() != path || issue.layer.as_str() != ISSUE_RIGHTS
    });
    if let Some(message) = message {
        data.parse_issues.push(MetadataParseIssue {
            path: path.to_string(),
            layer: ISSUE_RIGHTS.to_string(),
            owner: role.to_string(),
            message,
        });
    }
}

fn add_flags(role: &str, access: &RoleAccess, rows: &mut Rows, data: &mut BslData) {
    if let Some(&at) = rows.flags.get(role) {
        if let Some(row) = data.role_flags.get_mut(at) {
            row.set_for_new_objects |= access.set_for_new_objects;
            row.set_for_attributes_by_default |= access.set_for_attributes_by_default;
            row.independent_rights_of_child_objects |= access.independent_rights_of_child_objects;
        }
        return;
    }
    rows.flags.insert(role.to_string(), data.role_flags.len());
    data.role_flags.push(RoleRightsFlags {
        role_name: role.to_string(),
        set_for_new_objects: access.set_for_new_objects,
        set_for_attributes_by_default: access.set_for_attributes_by_default,
        independent_rights_of_child_objects: access.independent_rights_of_child_objects,
    });
}

fn add_role(role: &str, source: &str, access: RoleAccess, rows: &mut Rows, data: &mut BslData) {
    add_flags(role, &access, rows, data);
    set_issue(source, role, access.incomplete, data);
    for right in access.rights {
        let object_name_key = ci_bsl_base::key(right.object_name.as_str());
        let id = (
            role.to_string(),
            right.object_name.clone(),
            right.right_name.clone(),
        );
        if right.granted && rows.rights.insert(id.clone()) {
            data.role_rights.push(RoleRight {
                role_name: role.to_string(),
                object_name: right.object_name.clone(),
                right_name: right.right_name.clone(),
                object_name_key: object_name_key.clone(),
            });
        }
        // Подробности — только там, где есть запрет или ограничение записей.
        if right.granted && !right.restricted {
            continue;
        }
        if rows.details.insert((id.0, id.1, id.2, right.granted)) {
            data.role_details.push(RoleRightsDetail {
                role_name: role.to_string(),
                object_name: right.object_name,
                object_name_key,
                right_name: right.right_name,
                granted: right.granted,
            });
        }
    }
}

/// `folder` - папка роли, она и есть её имя.
fn add_file(path: &str, folder: &str, scan: &Scan, rows: &mut Rows, data: &mut BslData) {
    let role = nfc(folder);
    let role = role.as_str();
    let source = paths::relative(scan.root.as_str(), path);
    match scan.read_text(path) {
        Ok(content) => {
            let mut access = parse_role_access(content.as_str());
            if content.trim().is_empty() {
                access.incomplete = Some("файл прав пуст".to_string());
            }
            add_role(role, source.as_str(), access, rows, data);
        }
        Err(reason) => {
            let message = format!("файл прав не прочитан: {reason}");
            set_issue(source.as_str(), role, Some(message), data);
        }
    }
}

fn new_rows() -> Rows {
    Rows {
        flags: HashMap::new(),
        rights: HashSet::new(),
        details: HashSet::new(),
    }
}

/// Роли выгрузки Конфигуратора. Имя роли — папка на два уровня выше файла.
pub fn collect(scan: &Scan, data: &mut BslData) {
    let mut rows = new_rows();
    for area in &scan.areas {
        let dir = paths::join(area.as_str(), "Roles");
        for path in &scan.rights {
            if !paths::is_under(path.as_str(), dir.as_str()) {
                continue;
            }
            if let Some(ext) = paths::parent(path.as_str()) {
                let role = paths::parent_name(ext);
                if !role.is_empty() {
                    add_file(path.as_str(), role, scan, &mut rows, data);
                }
            }
        }
    }
}

/// Роли проектов EDT, основа первой.
pub fn collect_edt(sources: &[String], scan: &Scan, data: &mut BslData) {
    let mut rows = new_rows();
    for src in sources {
        let dir = paths::join(src.as_str(), "Roles");
        for entry in scan.list_dir(dir.as_str()) {
            let role_dir = paths::join(dir.as_str(), entry.name.as_str());
            let path = paths::join(role_dir.as_str(), "Rights.rights");
            if scan.is_file(path.as_str()) {
                add_file(path.as_str(), entry.name.as_str(), scan, &mut rows, data);
            }
        }
    }
}
