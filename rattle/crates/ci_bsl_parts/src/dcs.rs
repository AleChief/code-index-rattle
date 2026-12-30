//! Разбор схемы компоновки данных (`xml/dcs.rs`). Незнакомые теги пропускаются,
//! ошибка — только непарсимый XML.

use crate::types;
use ci_xml::{Attribute, Event, Reader, local_name};

/// Предел вложенности объединений и вложенных схем: глубже секции не читаются.
const MAX_DEPTH: usize = 64;

/// Предел вложенности элементов файла: глубже разбор отказывается.
const MAX_XML_DEPTH: usize = 500;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Schema {
    pub title: Option<String>,
    pub data_sets: Vec<DataSet>,
    pub links: Vec<SetLink>,
    pub calculated_fields: Vec<CalculatedField>,
    pub totals: Vec<TotalField>,
    pub parameters: Vec<Parameter>,
    pub variants: Vec<Variant>,
    pub templates_count: usize,
    pub nested_schemas: Vec<NestedSchema>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct NestedSchema {
    pub name: String,
    pub title: Option<String>,
    pub schema: Schema,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DataSet {
    pub name: String,
    /// `query`, `object` или `union`; неизвестный вид — `query`.
    pub kind: String,
    pub data_source: Option<String>,
    pub object_name: Option<String>,
    pub query: Option<String>,
    /// Поля вместе с вложенными в папки, плоским списком.
    pub fields: Vec<Field>,
    /// Части объединения.
    pub items: Vec<DataSet>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Field {
    pub name: String,
    pub title: Option<String>,
    pub value_type: Option<String>,
    /// Имя первого тега внутри `<role>` со значением `true`.
    pub role: Option<String>,
    pub is_folder: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SetLink {
    pub source: String,
    pub destination: String,
    pub source_expression: Option<String>,
    pub destination_expression: Option<String>,
    pub parameter: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CalculatedField {
    pub name: String,
    pub expression: Option<String>,
    pub title: Option<String>,
    pub value_type: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TotalField {
    pub name: String,
    pub expression: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Parameter {
    pub name: String,
    pub title: Option<String>,
    pub value_type: Option<String>,
    pub value: Option<String>,
    pub use_restriction: bool,
    pub expression: Option<String>,
    /// Платформа пишет тег только при `false`, поэтому без тега — `true`.
    pub available_as_field: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Variant {
    pub name: String,
    pub presentation: Option<String>,
}

struct Node {
    name: String,
    xsi_type: String,
    text: String,
    children: Vec<usize>,
}

/// Дерево элементов. Узлы лежат в одном списке, дети — их номера: глубина
/// файла не превращается в глубину рекурсии.
struct Tree {
    nodes: Vec<Node>,
}

impl Tree {
    fn add(&mut self, name: &str, attributes: Vec<Attribute>) -> usize {
        let mut xsi_type = String::new();
        for attribute in attributes {
            if local_name(attribute.name.as_str()) == "type" {
                xsi_type = attribute.value;
            }
        }
        let name = local_name(name).to_string();
        self.nodes.push(Node {
            name,
            xsi_type,
            text: String::new(),
            children: Vec::new(),
        });
        self.nodes.len() - 1
    }

    /// Дерево и номер корня.
    fn parse(content: &str) -> Result<(Tree, usize), String> {
        let mut reader = Reader::new(content);
        let mut tree = Tree { nodes: Vec::new() };
        let mut open: Vec<usize> = Vec::new();
        let mut root: Option<usize> = None;
        loop {
            match reader.next() {
                Ok(Event::Start { name, .. }) => {
                    if open.len() >= MAX_XML_DEPTH {
                        return Err(format!(
                            "DCS XML: вложенность элементов больше {MAX_XML_DEPTH}"
                        ));
                    }
                    let node = tree.add(name.as_str(), reader.attributes_blank());
                    open.push(node);
                }
                Ok(Event::Empty { name, .. }) => {
                    let node = tree.add(name.as_str(), reader.attributes_blank());
                    tree.attach(node, &open, &mut root);
                }
                Ok(Event::End { .. }) => {
                    if let Some(node) = open.pop() {
                        tree.attach(node, &open, &mut root);
                    }
                }
                Ok(Event::Text(part)) => {
                    if let Some(&node) = open.last() {
                        tree.nodes[node].text.push_str(part.as_str());
                    }
                }
                Ok(Event::Eof) => break,
                Ok(_) => {}
                Err(error) => {
                    return Err(format!(
                        "DCS XML: ошибка парсинга на позиции {}: {}",
                        reader.offset(),
                        error.message
                    ));
                }
            }
        }
        match root {
            Some(root) => Ok((tree, root)),
            None => Err("DCS XML: документ не содержит элементов".to_string()),
        }
    }

    fn attach(&mut self, node: usize, open: &[usize], root: &mut Option<usize>) {
        match open.last() {
            Some(&parent) => self.nodes[parent].children.push(node),
            None => *root = Some(node),
        }
    }

    /// Первый прямой ребёнок с таким именем, регистр неважен.
    fn child(&self, node: usize, name: &str) -> Option<usize> {
        for &child in &self.nodes[node].children {
            if self.nodes[child].name.as_str().eq_ignore_ascii_case(name) {
                return Some(child);
            }
        }
        None
    }

    fn text(&self, node: usize) -> Option<String> {
        let text = self.nodes[node].text.as_str().trim();
        if text.is_empty() {
            None
        } else {
            Some(text.to_string())
        }
    }

    fn child_text(&self, node: usize, name: &str) -> Option<String> {
        self.text(self.child(node, name)?)
    }

    /// Текст первого из двух тегов, где он есть.
    fn either_text(&self, node: usize, first: &str, second: &str) -> Option<String> {
        let found = self.child_text(node, first);
        if found.is_some() {
            found
        } else {
            self.child_text(node, second)
        }
    }

    /// Все потомки с таким именем в порядке файла.
    fn descendants(&self, node: usize, name: &str) -> Vec<usize> {
        let mut found: Vec<usize> = Vec::new();
        let mut queue: Vec<usize> = Vec::new();
        self.push_children(node, &mut queue);
        while let Some(next) = queue.pop() {
            if self.nodes[next].name.as_str().eq_ignore_ascii_case(name) {
                found.push(next);
            }
            self.push_children(next, &mut queue);
        }
        found
    }

    /// Кладёт детей в обратном порядке: снимать их будут с конца.
    fn push_children(&self, node: usize, queue: &mut Vec<usize>) {
        let children = &self.nodes[node].children;
        let mut at = children.len();
        while at > 0 {
            at -= 1;
            queue.push(children[at]);
        }
    }

    /// Элементы коллекции: повтор самого элемента (`<dataSet>`) или повтор
    /// контейнера (`<dataSets>`) с элементами внутри.
    fn elements(&self, parent: usize, singular: &str) -> Vec<usize> {
        let plural = format!("{singular}s");
        let mut found: Vec<usize> = Vec::new();
        for &child in &self.nodes[parent].children {
            let name = self.nodes[child].name.as_str().to_lowercase();
            if name.as_str() == singular {
                found.push(child);
            } else if name == plural {
                let inner = &self.nodes[child].children;
                let mut wrapped = !inner.is_empty();
                for &node in inner {
                    if self.nodes[node].name.as_str().to_lowercase().as_str() != singular {
                        wrapped = false;
                    }
                }
                if wrapped {
                    found.extend(inner.iter().copied());
                } else {
                    found.push(child);
                }
            }
        }
        found
    }

    /// Русское представление из `<v8:item>`, иначе первое непустое, иначе текст
    /// самого тега: так записано представление варианта настроек.
    fn presentation(&self, node: usize) -> Option<String> {
        let items = self.descendants(node, "item");
        for &item in &items {
            if self.child_text(item, "lang").as_deref() == Some("ru") {
                let content = self.child_text(item, "content");
                if content.is_some() {
                    return content;
                }
            }
        }
        for &item in &items {
            let content = self.child_text(item, "content");
            if content.is_some() {
                return content;
            }
        }
        for content in self.descendants(node, "content") {
            let text = self.text(content);
            if text.is_some() {
                return text;
            }
        }
        self.text(node)
    }

    fn child_presentation(&self, node: usize, name: &str) -> Option<String> {
        self.presentation(self.child(node, name)?)
    }

    fn value_type(&self, node: usize) -> Option<String> {
        let value_type = self.child(node, "valueType")?;
        let mut found: Vec<String> = Vec::new();
        for node in self.descendants(value_type, "Type") {
            if let Some(text) = self.text(node) {
                found.push(normal_type(text));
            }
        }
        if found.is_empty() {
            None
        } else {
            Some(types::pretty_types(&found))
        }
    }

    fn role(&self, node: usize) -> Option<String> {
        for &child in &self.nodes[self.child(node, "role")?].children {
            if self.nodes[child]
                .text
                .as_str()
                .trim()
                .eq_ignore_ascii_case("true")
            {
                return Some(self.nodes[child].name.clone());
            }
        }
        None
    }

    fn field(&self, node: usize) -> Field {
        let is_folder = self.nodes[node]
            .xsi_type
            .as_str()
            .contains("DataSetFieldFolder");
        Field {
            name: self
                .either_text(node, "dataPath", "field")
                .unwrap_or_default(),
            title: self.child_presentation(node, "title"),
            value_type: if is_folder {
                None
            } else {
                self.value_type(node)
            },
            role: self.role(node),
            is_folder,
        }
    }

    fn data_set(&self, node: usize, level: usize) -> DataSet {
        let xsi_type = self.nodes[node].xsi_type.as_str();
        let kind = if xsi_type.contains("DataSetObject") {
            "object"
        } else if xsi_type.contains("DataSetUnion") {
            "union"
        } else {
            "query"
        };
        let query = match self.child(node, "query") {
            Some(query) => Some(self.nodes[query].text.as_str().trim_end().to_string()),
            None => None,
        };
        let mut fields: Vec<Field> = Vec::new();
        for field in self.elements(node, "field") {
            fields.push(self.field(field));
        }
        let mut items: Vec<DataSet> = Vec::new();
        if level < MAX_DEPTH {
            for item in self.elements(node, "item") {
                items.push(self.data_set(item, level + 1));
            }
        }
        DataSet {
            name: self
                .either_text(node, "name", "dataPath")
                .unwrap_or_default(),
            kind: kind.to_string(),
            data_source: self.either_text(node, "dataSource", "dataSources"),
            object_name: self.either_text(node, "objectName", "object"),
            query,
            fields,
            items,
        }
    }

    fn link(&self, node: usize) -> SetLink {
        let destination = self.either_text(node, "destinationDataSet", "destination");
        SetLink {
            source: self
                .either_text(node, "sourceDataSet", "source")
                .unwrap_or_default(),
            destination: destination.unwrap_or_default(),
            source_expression: self.child_text(node, "sourceExpression"),
            destination_expression: self.child_text(node, "destinationExpression"),
            parameter: self.child_text(node, "parameter"),
        }
    }

    fn parameter(&self, node: usize) -> Parameter {
        let restriction = self.child_text(node, "useRestriction");
        let available = self.child_text(node, "availableAsField");
        Parameter {
            name: self.child_text(node, "name").unwrap_or_default(),
            title: self.child_presentation(node, "title"),
            value_type: self.value_type(node),
            value: self.child_text(node, "value"),
            use_restriction: is_true(restriction.as_deref(), false),
            expression: self.child_text(node, "expression"),
            available_as_field: is_true(available.as_deref(), true),
        }
    }

    fn variant(&self, node: usize) -> Variant {
        let mut presentation = self.child_presentation(node, "presentation");
        if presentation.is_none() {
            presentation = self.child_presentation(node, "title");
        }
        Variant {
            name: self.child_text(node, "name").unwrap_or_default(),
            presentation,
        }
    }

    /// Секции одной схемы. Берутся только прямые дети: параметры и варианты
    /// вложенной схемы во внешнюю не попадают.
    fn schema(&self, node: usize, level: usize) -> Schema {
        let mut schema = Schema {
            title: self.child_presentation(node, "title"),
            templates_count: self.elements(node, "template").len(),
            ..Schema::default()
        };
        for item in self.elements(node, "dataset") {
            schema.data_sets.push(self.data_set(item, 1));
        }
        for item in self.elements(node, "datasetlink") {
            schema.links.push(self.link(item));
        }
        for item in self.elements(node, "calculatedfield") {
            schema.calculated_fields.push(CalculatedField {
                name: self
                    .either_text(item, "dataPath", "name")
                    .unwrap_or_default(),
                expression: self.child_text(item, "expression"),
                title: self.child_presentation(item, "title"),
                value_type: self.value_type(item),
            });
        }
        for item in self.elements(node, "totalfield") {
            schema.totals.push(TotalField {
                name: self
                    .either_text(item, "dataPath", "name")
                    .unwrap_or_default(),
                expression: self.child_text(item, "expression"),
            });
        }
        for item in self.elements(node, "parameter") {
            schema.parameters.push(self.parameter(item));
        }
        for item in self.elements(node, "settingsvariant") {
            schema.variants.push(self.variant(item));
        }
        if level >= MAX_DEPTH {
            return schema;
        }
        for item in self.elements(node, "nestedschema") {
            let inner = match self.child(item, "schema") {
                Some(inner) => self.schema(inner, level + 1),
                None => Schema::default(),
            };
            schema.nested_schemas.push(NestedSchema {
                name: self.child_text(item, "name").unwrap_or_default(),
                title: self.child_presentation(item, "title"),
                schema: inner,
            });
        }
        schema
    }
}

/// `true` в любом регистре; без тега — `missing`.
fn is_true(text: Option<&str>, missing: bool) -> bool {
    match text {
        Some(text) => text.eq_ignore_ascii_case("true"),
        None => missing,
    }
}

/// Приводит тип к записи Конфигуратора. Любой префикс, кроме `xs` и `v8`, —
/// пространство текущей конфигурации: EDT объявляет его под случайным именем.
fn normal_type(text: String) -> String {
    match text.as_str().split_once(':') {
        None => types::edt_type_to_cfg(text.as_str()),
        Some((prefix, rest)) if prefix != "xs" && prefix != "v8" => format!("cfg:{rest}"),
        Some(_) => text,
    }
}

/// Схема из текста файла. Посторонний корень даёт пустую схему.
pub fn parse(content: &str) -> Result<Schema, String> {
    let (tree, root) = Tree::parse(content)?;
    if tree.nodes[root].name.as_str() != "DataCompositionSchema" {
        return Ok(Schema::default());
    }
    Ok(tree.schema(root, 1))
}

/// Схема ли это компоновки: смотрит на первый открывающий тег.
pub fn is_schema(content: &str) -> bool {
    let mut reader = Reader::new(content);
    loop {
        match reader.next() {
            Ok(Event::Start { name, .. }) => {
                return local_name(name.as_str()) == "DataCompositionSchema";
            }
            Ok(Event::Eof) | Err(_) => return false,
            Ok(_) => {}
        }
    }
}
