//! Временный репозиторий для тестов.
#![allow(dead_code)]

use ci_base::index::{FileEntry, Index};
use ci_bsl_base::BslData;
use ci_bsl_meta::files::Repo;

pub struct Fixture {
    pub root: String,
}

impl Fixture {
    /// Пустая папка; `name` — имя теста, оно не повторяется.
    pub fn new(name: &str) -> Fixture {
        let folder = format!("ci_bsl_meta-{}-{name}", std::process::id());
        let root = std::env::temp_dir().join(folder);
        let root = root.to_string_lossy().to_string();
        let _ = std::fs::remove_dir_all(root.as_str());
        std::fs::create_dir_all(root.as_str()).unwrap();
        Fixture { root }
    }

    pub fn write(&self, path: &str, content: &str) {
        self.write_bytes(path, content.as_bytes());
    }

    pub fn write_bytes(&self, path: &str, content: &[u8]) {
        let full = format!("{}/{path}", self.root);
        let end = full.rfind('/').unwrap();
        std::fs::create_dir_all(&full[..end]).unwrap();
        std::fs::write(full.as_str(), content).unwrap();
    }

    pub fn repo(&self) -> Repo {
        Repo::open(self.root.as_str())
    }

    /// Таблицы крейта; `indexed` — файлы, попавшие в индекс.
    pub fn collect(&self, indexed: &[&str]) -> BslData {
        let mut files: Vec<FileEntry> = Vec::new();
        for path in indexed {
            files.push(FileEntry {
                path: path.to_string(),
                ..FileEntry::default()
            });
        }
        let index = Index::build(self.root.clone(), files);
        let mut data = BslData::default();
        ci_bsl_meta::collect(&index, &mut data);
        data
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.root.as_str());
    }
}

/// `Configuration.xml` с перечнем объектов: пары вид и имя.
pub fn configuration(objects: &[(&str, &str)]) -> String {
    let mut list = String::new();
    for (kind, name) in objects {
        list.push_str(format!("<{kind}>{name}</{kind}>").as_str());
    }
    format!(
        "<MetaDataObject><Configuration><ChildObjects>{list}</ChildObjects></Configuration></MetaDataObject>"
    )
}

/// Описание объекта с UUID и свойствами шапки.
pub fn object(kind: &str, uuid: &str, name: &str, properties: &str) -> String {
    format!(
        "<MetaDataObject><{kind} uuid=\"{uuid}\"><Properties><Name>{name}</Name>{properties}\
         </Properties></{kind}></MetaDataObject>"
    )
}

pub fn sorted(mut lines: Vec<String>) -> Vec<String> {
    lines.sort_by(|a: &String, b: &String| a.cmp(b));
    lines
}

/// Полное имя, вид, UUID и путь каждого модуля.
pub fn module_lines(data: &BslData) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for row in &data.modules {
        lines.push(format!(
            "{} {} {}",
            row.full_name,
            row.object_id,
            row.code_path.as_deref().unwrap_or("-")
        ));
    }
    sorted(lines)
}

/// Имя объекта и его область.
pub fn object_lines(data: &BslData) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for row in &data.objects {
        lines.push(format!("{} [{}]", row.full_name, row.sub_config));
    }
    sorted(lines)
}

pub fn passport(data: &BslData, full_name: &str) -> String {
    for row in &data.objects {
        if row.full_name == full_name {
            assert_eq!(row.meta_type, "Template");
            return row.attributes_json.clone().unwrap_or_default();
        }
    }
    panic!("нет {full_name}: {:?}", object_lines(data));
}
