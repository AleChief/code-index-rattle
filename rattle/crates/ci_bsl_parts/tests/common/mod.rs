//! Временная выгрузка для тестов.
#![allow(dead_code)]

use ci_base::index::{FileEntry, Index};
use ci_bsl_base::{BslData, MetadataObject};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

pub struct Repo {
    pub root: String,
    folder: String,
    pub objects: Vec<MetadataObject>,
    files: Vec<String>,
}

impl Repo {
    pub fn new() -> Repo {
        Repo::under("")
    }

    /// Корень репозитория — `inner` внутри своей временной папки.
    pub fn under(inner: &str) -> Repo {
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("ci_bsl_parts_{}_{}", std::process::id(), number);
        let folder = std::env::temp_dir()
            .join(name)
            .to_string_lossy()
            .to_string();
        let root = if inner.is_empty() {
            folder.clone()
        } else {
            format!("{folder}/{inner}")
        };
        std::fs::create_dir_all(root.as_str()).unwrap();
        Repo {
            root,
            folder,
            objects: Vec::new(),
            files: Vec::new(),
        }
    }

    pub fn path(&self, inner: &str) -> String {
        format!("{}/{}", self.root, inner)
    }

    pub fn write(&mut self, inner: &str, content: &str) {
        self.write_bytes(inner, content.as_bytes());
    }

    pub fn write_bytes(&mut self, inner: &str, content: &[u8]) {
        let path = self.path(inner);
        std::fs::create_dir_all(std::path::Path::new(path.as_str()).parent().unwrap()).unwrap();
        std::fs::write(path.as_str(), content).unwrap();
        self.files.push(inner.to_string());
    }

    /// Строка перечня объектов: её даёт `ci_bsl_meta`.
    pub fn object(&mut self, meta_type: &str, name: &str) {
        self.objects.push(MetadataObject {
            full_name: format!("{meta_type}.{name}"),
            meta_type: meta_type.to_string(),
            name: name.to_string(),
            ..MetadataObject::default()
        });
    }

    /// Собирает таблицы. В индексе есть все записанные файлы, кроме двоичных.
    pub fn collect(&self) -> BslData {
        let mut files: Vec<FileEntry> = Vec::new();
        for path in &self.files {
            if !path.ends_with(".zip") && !path.ends_with(".mxlx") {
                files.push(FileEntry {
                    path: path.clone(),
                    ..FileEntry::default()
                });
            }
        }
        let index = Index::build(self.root.clone(), files);
        let mut data = BslData {
            objects: self.objects.clone(),
            ..BslData::default()
        };
        ci_bsl_parts::collect(&index, &mut data);
        data
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.folder.as_str());
    }
}

/// Связи одного вида: откуда и куда.
pub fn links(data: &BslData, kind: &str) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = Vec::new();
    for row in &data.data_links {
        if row.link_kind == kind {
            found.push((row.from_object.clone(), row.to_object.clone()));
        }
    }
    found
}

pub fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

/// Минимальный проект EDT: признак формата и один справочник.
pub fn edt_stand(repo: &mut Repo, project: &str) {
    repo.write(
        &format!("{project}src/Configuration/Configuration.mdo"),
        r#"<?xml version="1.0" encoding="UTF-8"?>
<mdclass:Configuration xmlns:mdclass="http://g5.1c.ru/v8/dt/metadata/mdclass" uuid="cfg">
  <name>Конфигурация</name>
</mdclass:Configuration>"#,
    );
    repo.write(
        &format!("{project}src/Catalogs/Товары/Товары.mdo"),
        r#"<?xml version="1.0" encoding="UTF-8"?>
<mdclass:Catalog xmlns:mdclass="http://g5.1c.ru/v8/dt/metadata/mdclass" uuid="cat">
  <name>Товары</name>
  <synonym><key>ru</key><value>Товары</value></synonym>
</mdclass:Catalog>"#,
    );
}

/// Схема компоновки с одним набором и запросом.
pub const DCS_WITH_QUERY: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<DataCompositionSchema xmlns="http://v8.1c.ru/8.1/data-composition-system/schema"
    xmlns:v8="http://v8.1c.ru/8.1/data/core"
    xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <dataSets>
    <name>НаборДанных1</name>
    <field xsi:type="DataSetFieldField">
      <dataPath>Контрагент</dataPath>
      <title xsi:type="v8:LocalStringType">
        <v8:item><v8:lang>ru</v8:lang><v8:content>Контрагент</v8:content></v8:item>
      </title>
    </field>
    <query>ВЫБРАТЬ Контрагент ИЗ Справочник.Контрагенты</query>
  </dataSets>
  <parameters>
    <name>НачалоПериода</name>
  </parameters>
  <settingsVariants>
    <dcsset:name xmlns:dcsset="http://v8.1c.ru/8.1/data-composition-system/settings">Основной</dcsset:name>
  </settingsVariants>
</DataCompositionSchema>"#;

/// Подсистемы-тёзки: путь относительно `Subsystems` и состав.
pub const NAMESAKES: &[(&str, &[&str])] = &[
    ("Производство", &["Catalog.Цеха"]),
    ("Справочники", &[]),
    (
        "Справочники/Subsystems/Производство",
        &["Catalog.Номенклатура"],
    ),
    ("Продажи", &["Document.Реализация"]),
    (
        "Продажи/Subsystems/ЭлектронныеДокументы",
        &["Document.ЭДПродажи", "Catalog.Общий"],
    ),
    ("Продажи/Subsystems/Розница", &["Catalog.Кассы"]),
    (
        "Продажи/Subsystems/Розница/Subsystems/ЭлектронныеДокументы",
        &["Document.ЧекЭД"],
    ),
    ("Покупки", &[]),
    (
        "Покупки/Subsystems/ЭлектронныеДокументы",
        &["Document.ЭДПокупки", "Catalog.Общий"],
    ),
];

/// Ожидаемый состав тёзок по полным именам, по возрастанию.
pub fn namesake_links() -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = Vec::new();
    for (path, items) in NAMESAKES {
        let name = format!("Subsystem.{}", path.replace("/Subsystems/", ".Subsystem."));
        for item in *items {
            found.push((name.clone(), item.to_string()));
        }
    }
    found.sort();
    found
}
