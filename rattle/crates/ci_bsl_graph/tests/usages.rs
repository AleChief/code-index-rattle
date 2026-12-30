//! Обращения и слова процедур по файлам на диске: тесты оригинала и файлы сверх предела размера.

use ci_base::index::{FileEntry, Index};
use ci_base::types::ParsedFunction;
use ci_bsl_base::{BslData, CodeUsage, MetadataObject};
use ci_bsl_graph::terms::{MECH_SIGNATURE, procedure_terms};
use ci_bsl_graph::usages::xml_usages;
use std::path::PathBuf;

const MODULE: &str = "CommonModules/РаботаСоШтрихкодами/Ext/Module.bsl";

/// Папка выгрузки, которая удаляется вместе с тестом.
struct Repo {
    root: PathBuf,
}

impl Repo {
    fn new(name: &str, files: &[(&str, &str)]) -> Repo {
        let root = std::env::temp_dir().join(format!("ci_bsl_graph-{}-{name}", std::process::id()));
        for (path, text) in files {
            let full = root.join(path);
            std::fs::create_dir_all(full.parent().unwrap()).unwrap();
            std::fs::write(full, text).unwrap();
        }
        Repo { root }
    }

    fn index(&self, files: Vec<FileEntry>) -> Index {
        Index::build(self.root.to_str().unwrap().to_string(), files)
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn module(path: &str, content: &str, functions: &[(&str, usize)]) -> FileEntry {
    let mut file = FileEntry {
        path: path.to_string(),
        language: "bsl".to_string(),
        content: content.to_string(),
        ..FileEntry::default()
    };
    for (name, line_start) in functions {
        let (name, line_start) = (name.to_string(), *line_start);
        file.parsed.functions.push(ParsedFunction {
            name,
            line_start,
            ..ParsedFunction::default()
        });
    }
    file
}

fn shown(usage: &CodeUsage) -> (&str, Option<&str>, &str, &str, usize) {
    let (object, member) = (usage.object_ref.as_str(), usage.member_path.as_deref());
    (
        object,
        member,
        usage.usage_kind.as_str(),
        usage.file_path.as_str(),
        usage.line,
    )
}

#[test]
fn usages_from_modules_and_queries() {
    let path = "CommonModules/М/Ext/Module.bsl";
    let text = "Процедура П()\n\tДок = Документы.РеализацияТоваровУслуг.СоздатьДокумент();\n\t\
                Текст = \"ВЫБРАТЬ Ссылка ИЗ Документ.Заказ.Товары\";\nКонецПроцедуры";
    let repo = Repo::new("modules", &[(path, text)]);
    let expected = [
        ("Document.РеализацияТоваровУслуг", None, "manager", path, 2),
        ("Document.Заказ", Some("Товары"), "query", path, 3),
    ];
    let mut data = BslData::default();
    ci_bsl_graph::collect(&repo.index(vec![module(path, text, &[])]), &mut data);
    assert_eq!(
        data.code_usages.iter().map(shown).collect::<Vec<_>>(),
        expected
    );

    // Файл сверх предела размера: текст индекс не хранит, а обращения те же.
    let mut big = module(path, "", &[]);
    big.oversize = true;
    data = BslData::default();
    ci_bsl_graph::collect(&repo.index(vec![big]), &mut data);
    assert_eq!(
        data.code_usages.iter().map(shown).collect::<Vec<_>>(),
        expected
    );
}

#[test]
fn config_dump_info_is_not_an_xml_usage_source() {
    let form = "Catalogs/А/Forms/Ф/Ext/Form.xml";
    let repo = Repo::new(
        "xml",
        &[
            (
                "ConfigDumpInfo.xml",
                "<ConfigDumpInfo><ConfigVersions><Metadata><Picture>CommonPicture.Секрет</Picture>\
                 </Metadata></ConfigVersions></ConfigDumpInfo>",
            ),
            (
                form,
                "<Form><Picture><xr:Ref>CommonPicture.Настоящий</xr:Ref></Picture>\
                 <TextColor>style:НовыйЦвет</TextColor></Form>",
            ),
        ],
    );
    let found = xml_usages(&repo.index(Vec::new()));
    let mut refs: Vec<_> = found.iter().map(shown).collect();
    refs.sort();
    assert_eq!(
        refs,
        [
            ("CommonPicture.Настоящий", None, "common_picture", form, 1),
            ("StyleItem.НовыйЦвет", None, "style_item", form, 1),
        ]
    );
}

/// Слова имени, синоним объекта и комментарий над процедурой с директивой.
#[test]
fn terms_include_name_synonym_and_comment() {
    let text = "// Уточняет данные номенклатуры по штрихкоду.\n&НаСервере\n\
                Процедура УточнитьДанныеПоШтрихкоду() Экспорт\nКонецПроцедуры\n\n\
                // Печатает этикетку со штрихкодом.\nПроцедура НапечататьЭтикетку() Экспорт\n\
                КонецПроцедуры\n";
    let functions = [("УточнитьДанныеПоШтрихкоду", 3), ("НапечататьЭтикетку", 7)];
    let repo = Repo::new("terms", &[(MODULE, text)]);
    let mut data = BslData::default();
    data.objects.push(MetadataObject {
        full_name: "CommonModule.РаботаСоШтрихкодами".to_string(),
        synonym: Some("Работа со штрихкодами".to_string()),
        ..MetadataObject::default()
    });
    let mut big = module(MODULE, "", &functions);
    big.oversize = true;
    for file in [module(MODULE, text, &functions), big] {
        let index = repo.index(vec![file]);
        data.files.clear();
        ci_bsl_graph::collect(&index, &mut data);
        let found = procedure_terms(&index, &mut data);
        assert_eq!(found.len(), 2);
        assert_eq!(
            found[0].proc_key,
            format!("{MODULE}::УточнитьДанныеПоШтрихкоду")
        );
        assert_eq!(found[0].signature, MECH_SIGNATURE);
        for part in [
            "уточнить данные по штрихкоду",
            "работа со штрихкодами",
            "уточняет данные номенклатуры",
        ] {
            assert!(found[0].terms.contains(part), "{part}: {}", found[0].terms);
        }
        for part in ["напечатать этикетку", "печатает этикетку"] {
            assert!(found[1].terms.contains(part), "{part}: {}", found[1].terms);
        }
    }
}
