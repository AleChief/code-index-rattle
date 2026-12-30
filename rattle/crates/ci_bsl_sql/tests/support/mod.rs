//! Маленький репозиторий 1С и вызов `bsl_sql` на нём.
#![allow(dead_code)]

use ci_base::index::{Category, FileEntry, Index};
use ci_base::types::{ParseResult, ParsedFunction};
use ci_bsl_base::{BslData, MetadataModule, MetadataObject};
use ci_bsl_graph::terms::ProcedureTerms;
use ci_bsl_tools::BslRepo;
use ci_json::Json;
use ci_tools::Limits;
use std::time::Duration;

pub struct World {
    pub index: Index,
    pub data: BslData,
    pub terms: Vec<ProcedureTerms>,
}

pub fn object(meta_type: &str, name: &str) -> MetadataObject {
    MetadataObject {
        full_name: format!("{meta_type}.{name}"),
        meta_type: meta_type.to_string(),
        name: name.to_string(),
        synonym: Some(name.to_string()),
        attributes_json: Some("[]".to_string()),
        synonyms_json: None,
        sub_config: String::new(),
    }
}

fn function(name: &str, line: usize) -> ParsedFunction {
    ParsedFunction {
        name: name.to_string(),
        line_start: line,
        line_end: line + 2,
        body: format!("Процедура {name}()\nКонецПроцедуры"),
        ..ParsedFunction::default()
    }
}

pub fn file(path: &str, names: &[&str]) -> FileEntry {
    let mut parsed = ParseResult::default();
    for name in names {
        parsed
            .functions
            .push(function(name, parsed.functions.len() * 4 + 1));
    }
    let content = "Процедура".to_string();
    FileEntry {
        path: path.to_string(),
        language: "bsl".to_string(),
        category: Category::Code,
        also_text: false,
        content_hash: "00".to_string(),
        size: content.len() as i64,
        mtime: 5,
        indexed_at: "2026-01-02 03:04:05".to_string(),
        lines_total: 10,
        oversize: false,
        content,
        marks: Default::default(),
        parsed,
    }
}

impl World {
    /// Два объекта, два модуля, три процедуры.
    pub fn new() -> World {
        let mut data = BslData::default();
        data.objects.push(object("Catalog", "Контрагенты"));
        data.objects.push(object("Document", "Реализация"));
        data.modules.push(MetadataModule {
            full_name: "Document.Реализация.ObjectModule".to_string(),
            object_name: "Реализация".to_string(),
            module_type: "ObjectModule".to_string(),
            code_path: Some("b.bsl".to_string()),
            ..MetadataModule::default()
        });
        let files = vec![
            file("a.bsl", &["Найти", "Записать"]),
            file("b.bsl", &["Провести"]),
        ];
        let terms = vec![ProcedureTerms {
            proc_key: "ОбщегоНазначения.bsl::НайтиПоШтрихкоду".to_string().into(),
            terms: "найти по штрихкоду, поиск номенклатуры".to_string().into(),
            signature: "mech:v1".to_string().into(),
        }];
        World {
            index: Index::build("/tmp".to_string(), files),
            data,
            terms,
        }
    }

    pub fn call_within(&self, args: &str, limits: &Limits, timeout: Duration) -> Json {
        let tables = ci_bsl_store::build(&self.data, &self.terms, &[0; 32], &[]).unwrap();
        let repo = BslRepo {
            alias: "ut",
            index: &self.index,
            data: &tables,
        };
        let args = Json::parse(args).unwrap();
        let reply = ci_bsl_sql::call_within(&repo, &args, limits, timeout);
        assert!(!reply.is_error);
        Json::parse(reply.text.as_str()).unwrap()
    }

    /// Поле `result` ответа на аргументы JSON.
    pub fn call(&self, args: &str) -> Json {
        let answer = self.call_within(args, &Limits::standard(), Duration::from_secs(8));
        answer.get("result").unwrap().clone()
    }

    pub fn sql(&self, sql: &str) -> Json {
        let args = Json::Object(vec![("sql".to_string(), Json::text(sql))]);
        self.call(args.to_text().as_str())
    }

    /// Строки ответа текстом JSON.
    pub fn rows(&self, sql: &str) -> String {
        let result = self.sql(sql);
        match result.get("rows") {
            Some(rows) => rows.to_text(),
            None => panic!("{sql}: {}", result.to_text()),
        }
    }

    pub fn error(&self, sql: &str) -> String {
        let result = self.sql(sql);
        match result.get("error").and_then(|error| error.as_str()) {
            Some(error) => error.to_string(),
            None => panic!("{sql}: нет ошибки, {}", result.to_text()),
        }
    }
}

pub fn texts(list: Option<&Json>) -> Vec<String> {
    let list = list.and_then(|list| list.as_array()).unwrap();
    list.iter()
        .map(|item| item.as_str().unwrap().to_string())
        .collect()
}
