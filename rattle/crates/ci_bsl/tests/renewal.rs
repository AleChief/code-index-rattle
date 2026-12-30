//! После любой правки данные обязаны быть теми же до байта, что и построенные с нуля.

use ci_base::index::Index;
use ci_base::paths::{BSL_CHANGES_FILE, BSL_FILE, repo_file};
use ci_bsl::{Bsl, ProcedureTerms};
use ci_bsl_base::BslData;
use ci_bsl_store::{Tables, build};
use common::{Folder, Random, open};
use std::collections::BTreeSet;
use std::path::Path;

mod common;

/// Модули, которые появляются, меняются и пропадают.
const MODULES: [&str; 29] = [
    "CommonModules/Общий/Ext/Module.bsl",
    "CommonModules/общий/Ext/Module.bsl",
    "CommonModules/Клиент/Ext/Module.bsl",
    "CommonModules/ОбщегоНазначения/Ext/Module.bsl",
    "CommonModules/Глобальный/Ext/Module.bsl",
    "sub/CommonModules/Клиент/Ext/Module.bsl",
    NESTED,
    "Catalogs/Товары/Ext/ManagerModule.bsl",
    "Catalogs/Товары/Ext/ObjectModule.bsl",
    "Catalogs/Товары/Forms/Форма/Ext/Form/Module.bsl",
    "Documents/Заказ/Ext/ManagerModule.bsl",
    "Documents/Заказ/Ext/ObjectModule.bsl",
    "Documents/Заказ/Forms/Форма/Ext/Form/Module.bsl",
    "Ext/ManagedApplicationModule.bsl",
    "Ext/SessionModule.bsl",
    "Extensions/Доп/CommonModules/Общий/Ext/Module.bsl",
    "Extensions/Доп/Catalogs/Товары/Ext/ObjectModule.bsl",
    "Extensions/Доп/Catalogs/Товары/Forms/Форма/Ext/Form/Module.bsl",
    "Extensions/Ещё/CommonModules/Клиент/Ext/Module.bsl",
    "Старое/Модуль.bsl",
    "Старое/ExternalDataProcessor.obj.bsl",
    "Старое/ExternalReport.obj.bsl",
    "Старое/Form/Форма/Form.obj.bsl",
    "Catalogs/Товары/Forms/Старая/Ext/Form.bin",
    "Catalogs/Товары/Forms/Старая/Ext/Form/Module.bsl",
    "external/Отчёт/Ext/ObjectModule.bsl",
    "external/Отчёт/Forms/Форма/Ext/Form.bin",
    "epf/Чистка/ExternalDataProcessor.obj.bsl",
    "epf/Чистка/DataProcessors/Товары/Forms/Форма/Ext/Form/Module.bsl",
];

/// Мало имён — много совпадений: свои, экспортные, общие с платформой и с коллекциями.
const NAMES: [&str; 10] = [
    "Начать",
    "начать",
    "Записать",
    "ПриЗаписи",
    "Сообщить",
    "Добавить",
    "ПолучитьМодуль",
    "ОбщийМодуль",
    "BeforeWrite",
    "Проверить",
];
const COMMON: [&str; 5] = ["Общий", "Клиент", "ОбщегоНазначения", "Глобальный", "Нет"];
const OBJECTS: [&str; 4] = [
    "Справочники.Товары",
    "Документы.Заказ",
    "Справочники.Нет",
    "Catalogs.Товары",
];
const SYNONYMS: [&str; 4] = ["", "Товар", "Заказ покупателя", "Номенклатура"];
const MODEL: &str = "openai:m";

/// Файлы, которые не меняются: рядом с ними правка мала.
const STEADY: usize = 24;

fn pick<'a>(random: &mut Random, from: &[&'a str]) -> &'a str {
    from[random.below(from.len())]
}

/// То же имя, иногда записанное другим регистром: в 1С он не значим.
fn cased(random: &mut Random, from: &[&str]) -> String {
    let name = pick(random, from);
    match random.below(8) {
        0 => name.to_uppercase(),
        1 => name.to_lowercase(),
        _ => name.to_string(),
    }
}

const FACTORY: &str = "Функция ОбщийМодуль(Имя) Экспорт
\tЕсли Метаданные.ОбщиеМодули.Найти(Имя) <> Неопределено Тогда
\t\tВозврат Вычислить(Имя);
\tИначеЕсли СтрЧислоВхождений(Имя, \".\") = 1 Тогда
\t\tВозврат СерверныйМодульМенеджера(Имя);
\tКонецЕсли;
КонецФункции
";

fn statement(random: &mut Random) -> String {
    let method = cased(random, &NAMES);
    let module = cased(random, &COMMON);
    let object = cased(random, &OBJECTS);
    match random.below(20) {
        0 | 1 => format!("{method}();"),
        2 | 3 => format!("{module}.{method}();"),
        4 => format!("{object}.{method}();"),
        5 => format!("Модуль = ОбщегоНазначения.ОбщийМодуль(\"{module}\"); Модуль.{method}();"),
        6 => format!("М = ОбщийМодуль(\"{object}\"); М.{method}();"),
        7 => format!("Модуль{module} = ПолучитьМодуль(); Модуль{module}.{method}();"),
        8 => format!("Объект.{method}();"),
        9 => format!("Кэш.{method}();"),
        10 => format!("Кэш = ОбщегоНазначения.ОбщийМодуль(\"{module}\");"),
        11 => "ПродолжитьВызов();".to_string(),
        12 => format!("Запрос.Текст = \"ВЫБРАТЬ * ИЗ {object}\";").replace("ики.", "ик."),
        13 => format!("Ссылка = {object}.ПустаяСсылка();"),
        14 => format!("Модуль{module}.{method}(1, 2);"),
        15 => format!("Результат = {method}().{method}();"),
        16 => "Массив.Добавить(1);".to_string(),
        17 => format!("ЭтотОбъект.{method}();"),
        18 => format!("{}.{method}();", cased(random, &["ЭтаФорма", "ThisForm"])),
        _ => "// ничего".to_string(),
    }
}

fn module_text(random: &mut Random) -> String {
    let mut out = String::new();
    if random.below(3) == 0 {
        let export = if random.below(2) == 0 {
            " Экспорт"
        } else {
            ""
        };
        out.push_str(format!("Перем Кэш{export};\n\n").as_str());
    }
    if random.below(5) == 0 {
        out.push_str(FACTORY);
    }
    for _ in 0..random.below(5) {
        let target = pick(random, &NAMES);
        match random.below(8) {
            0 | 5 => out.push_str(format!("&Вместо(\"{target}\")\n").as_str()),
            1 => out.push_str(format!("&После(\"{target}\")\n").as_str()),
            2 => out.push_str("&НаКлиенте\n"),
            3 => out.push_str(format!("// Делает {target} быстро.\n").as_str()),
            _ => {}
        }
        let (word, end) = if random.below(4) == 0 {
            ("Функция", "КонецФункции")
        } else {
            ("Процедура", "КонецПроцедуры")
        };
        let args = pick(random, &["", "Имя", "Отказ, Параметр = Неопределено"]);
        let export = if random.below(2) == 0 {
            " Экспорт"
        } else {
            ""
        };
        let name = cased(random, &NAMES);
        out.push_str(format!("{word} {name}({args}){export}\n").as_str());
        for _ in 0..random.below(5) {
            out.push_str(format!("\t{}\n", statement(random)).as_str());
        }
        out.push_str(format!("{end}\n\n").as_str());
    }
    if random.below(4) == 0 {
        out.push_str(format!("{}\n", statement(random)).as_str());
    }
    out
}

/// Файл выгрузки со случайными свойствами.
fn dump_file(random: &mut Random) -> (&'static str, String) {
    let name = cased(random, &NAMES);
    let module = pick(random, &COMMON);
    let synonym = pick(random, &SYNONYMS);
    let flag = random.below(2) == 0;
    let title = format!(
        "<Synonym><v8:item><v8:lang>ru</v8:lang><v8:content>{synonym}</v8:content></v8:item>\
         </Synonym>"
    );
    let start = "<MetaDataObject xmlns:v8=\"http://v8.1c.ru/8.3/data/core\">";
    let common = |name: &str| {
        format!(
            "{start}<CommonModule uuid=\"{name}\"><Properties><Name>{name}</Name>{title}\
             <Global>{flag}</Global><Server>true</Server></Properties></CommonModule>\
             </MetaDataObject>"
        )
    };
    let external = |kind: &str, name: &str| {
        format!(
            "{start}<{kind} uuid=\"{name}\"><Properties><Name>{name}</Name>{title}</Properties>\
             <ChildObjects><Attribute uuid=\"a\"><Properties><Name>{module}</Name><Type>\
             <v8:Type>cfg:CatalogRef.Товары</v8:Type></Type></Properties></Attribute>\
             <Form>Форма</Form></ChildObjects></{kind}></MetaDataObject>"
        )
    };
    match random.below(22) {
        16 | 17 => ("external/Отчёт.xml", external("ExternalReport", "Отчёт")),
        18 => ("other/Отчёт.xml", external("ExternalReport", "Отчёт")),
        19 => ("epf/Чистка/ExternalDataProcessor.json", "{}".to_string()),
        20 => (
            "epf/Чистка/DataProcessors/Товары/Товары.xml",
            external("DataProcessor", "Товары"),
        ),
        21 => (
            "epf/Чистка/DataProcessors/Товары/Forms/Форма/Ext/Form.xml",
            format!(
                "<Form uuid=\"form\"><Events><Event name=\"OnOpen\">{name}</Event></Events></Form>"
            ),
        ),
        0 => {
            let more = if flag {
                "<Catalog>Нет</Catalog>"
            } else {
                ""
            };
            (
                "Configuration.xml",
                format!(
                    "<MetaDataObject><Configuration><ChildObjects><Catalog>Товары</Catalog>{more}\
                     <Document>Заказ</Document><CommonModule>{module}</CommonModule>\
                     </ChildObjects></Configuration></MetaDataObject>"
                ),
            )
        }
        1 | 2 => (
            "Catalogs/Товары.xml",
            format!(
                "{start}<Catalog uuid=\"goods\"><Properties><Name>Товары</Name>{title}</Properties>\
                 <ChildObjects><Attribute uuid=\"a\"><Properties><Name>{name}</Name><Type>\
                 <v8:Type>cfg:DocumentRef.Заказ</v8:Type></Type></Properties></Attribute>\
                 <Form>Форма</Form></ChildObjects></Catalog></MetaDataObject>"
            ),
        ),
        3 => (
            "Documents/Заказ.xml",
            format!(
                "{start}<Document uuid=\"order\"><Properties><Name>Заказ</Name>{title}</Properties>\
                 <ChildObjects><Form>Форма</Form></ChildObjects></Document></MetaDataObject>"
            ),
        ),
        4 => ("CommonModules/Общий.xml", common("Общий")),
        5 => ("CommonModules/Глобальный.xml", common("Глобальный")),
        11 | 12 => ("Extensions/Доп/CommonModules/Общий.xml", common("Общий")),
        13 | 14 => (
            "Extensions/Доп/Catalogs/Товары.xml",
            format!(
                "{start}<Catalog uuid=\"goods\"><Properties><Name>Товары</Name>{title}</Properties>\
                 <ChildObjects><Form>Форма</Form></ChildObjects></Catalog></MetaDataObject>"
            ),
        ),
        6 | 7 => (
            "EventSubscriptions/Подписка.xml",
            format!(
                "{start}<EventSubscription><Properties><Name>Подписка</Name><Source>\
                 <v8:Type>cfg:DocumentObject.Заказ</v8:Type></Source><Event>BeforeWrite</Event>\
                 <Handler>CommonModule.{module}.{name}</Handler></Properties></EventSubscription>\
                 </MetaDataObject>"
            ),
        ),
        8 => (
            "Catalogs/Товары/Forms/Форма/Ext/Form.xml",
            format!(
                "<Form uuid=\"form\"><Events><Event name=\"OnOpen\">{name}</Event></Events></Form>"
            ),
        ),
        9 => (
            "Roles/Менеджер/Ext/Rights.xml",
            format!(
                "<Rights><object><name>Document.Заказ</name><right><name>Read</name>\
                 <value>{flag}</value></right></object></Rights>"
            ),
        ),
        10 => (
            "Extensions/Доп/Configuration.xml",
            format!(
                "<MetaDataObject><Configuration><Properties><Name>{module}</Name></Properties>\
                 <ChildObjects><Catalog>Товары</Catalog><CommonModule>Общий</CommonModule>\
                 </ChildObjects></Configuration>\
                 </MetaDataObject>"
            ),
        ),
        _ => (
            "ConfigDumpInfo.xml",
            format!(
                "<ConfigDumpInfo><ConfigVersions><Metadata name=\"CommonModule.{module}\" \
                 id=\"om\" configVersion=\"{flag}\"/></ConfigVersions></ConfigDumpInfo>"
            ),
        ),
    }
}

/// Обычный модуль неизменной части.
fn steady_text(number: usize) -> String {
    let mut random = Random(number as u64 + 77);
    let mut out = String::new();
    for procedure in 0..10 {
        let export = if random.below(3) == 0 {
            " Экспорт"
        } else {
            ""
        };
        out.push_str(format!("Процедура Дело{number}_{procedure}(){export}\n").as_str());
        for _ in 0..5 {
            out.push_str(format!("\t{}\n", statement(&mut random)).as_str());
        }
        out.push_str("КонецПроцедуры\n\n");
    }
    out
}

fn start(random: &mut Random) -> Folder {
    let folder = Folder::new();
    for number in 0..STEADY {
        let name = format!("CommonModules/Постоянный{number}/Ext/Module.bsl");
        folder.write(name.as_str(), steady_text(number).as_bytes());
        folder.date(name.as_str(), 1_600_000_000);
    }
    for name in MODULES {
        if random.below(3) > 0 {
            folder.write_module(name, &module_text(random), pick(random, &NAMES));
        }
    }
    for _ in 0..26 {
        let (name, text) = dump_file(random);
        folder.write(name, text.as_bytes());
    }
    folder
}

/// Одна случайная правка папки.
fn edit(folder: &Folder, random: &mut Random) {
    let name = pick(random, &MODULES);
    let path = folder.root.join(name);
    match random.below(16) {
        0..=4 => folder.write_module(name, &module_text(random), pick(random, &NAMES)),
        5 | 6 => {
            if let Ok(text) = std::fs::read_to_string(&path) {
                let line = format!("\t{}\nКонецПроцедуры", statement(random));
                let text = text.replacen("КонецПроцедуры", line.as_str(), 1);
                folder.write(name, text.as_bytes());
            }
        }
        7 => {
            if let Ok(text) = std::fs::read_to_string(&path) {
                folder.write(name, format!("// Строкой ниже.\n{text}").as_bytes());
            }
        }
        8 => drop(std::fs::remove_file(&path)),
        9 => {
            let to = folder.root.join(pick(random, &MODULES));
            if path.exists() {
                std::fs::create_dir_all(to.parent().unwrap()).unwrap();
                std::fs::rename(&path, &to).unwrap();
            }
        }
        10..=12 => {
            let (name, text) = dump_file(random);
            // Каждый восьмой файл оборван: пометка о повреждении появляется и уходит с правкой.
            let end = match random.below(8) {
                0 => text.floor_char_boundary(random.below(text.len())),
                _ => text.len(),
            };
            folder.write(name, &text.as_bytes()[..end]);
        }
        13 => {
            let (name, _) = dump_file(random);
            let _ = std::fs::remove_file(folder.root.join(name));
        }
        14 => {
            let number = random.below(STEADY);
            let name = format!("CommonModules/Постоянный{number}/Ext/Module.bsl");
            let text = steady_text(number + STEADY * random.below(2));
            folder.write(name.as_str(), text.as_bytes());
        }
        _ => {
            let text = format!("def {}():\n    build()\n", pick(random, &["build", "run"]));
            folder.write("tools/build.py", text.as_bytes());
        }
    }
}

/// Слова от модели для нескольких процедур, одна из которых могла уже пропасть.
fn enrich(bsl: &Bsl, random: &mut Random) -> Bsl {
    let mut all = bsl.terms().to_vec();
    for _ in 0..random.below(4) + 1 {
        if !all.is_empty() {
            let at = random.below(all.len());
            all[at] = ProcedureTerms {
                proc_key: all[at].proc_key.clone(),
                terms: format!("слово {}", random.below(5)).into(),
                signature: MODEL.into(),
            };
        }
    }
    bsl.with_terms(&all).unwrap()
}

/// Эталон строится в другой папке: взять готовое ему неоткуда, кроме слов от модели.
struct Reference {
    folder: Folder,
    words: Vec<ProcedureTerms>,
}

fn bytes(tables: &Tables, file: &str) -> Vec<u8> {
    let _ = std::fs::remove_file(file);
    tables.save(file).unwrap();
    std::fs::read(file).unwrap()
}

impl Reference {
    fn new() -> Reference {
        let folder = Folder::new();
        folder.write(".code-index/x", b"");
        Reference {
            folder,
            words: Vec::new(),
        }
    }

    fn compare(&mut self, bsl: &Bsl, index: &Index, about: &str) {
        let root = self.folder.text();
        let file = repo_file(root.as_str(), BSL_FILE);
        let words = build(&BslData::default(), &self.words, &[0xFF; 32], &[]).unwrap();
        bytes(&words, file.as_str());
        let scratch = open(index, root.as_str());
        let (new, whole) = (bsl.data(), scratch.data());
        assert!(new.digest() == whole.digest(), "отпечаток: {about}");
        assert_eq!(new.verify().ok(), Some(()), "{about}");
        same_tables(new, whole, about);
        // Время чтения файлов у них разное, остальное обязано совпасть до байта.
        let sides = new.sides().unwrap();
        let terms = whole.slice(0, whole.terms_count()).unwrap();
        let whole = build(&whole.to_data(), &terms, &whole.digest(), &sides).unwrap();
        let joined = new.whole().unwrap();
        assert!(
            bytes(&joined, file.as_str()) == bytes(&whole, file.as_str()),
            "{about}"
        );
        self.words = whole.enriched().unwrap();
        assert!(new.enriched().unwrap() == self.words, "слова: {about}");
    }
}

/// Поиск по таблицам, часть строк которых лежит в файле изменений.
fn same_tables(new: &Tables, whole: &Tables, about: &str) {
    let data = whole.to_data();
    let mut keys = BTreeSet::new();
    for edge in &data.call_graph {
        keys.insert(edge.caller_proc_key.to_string());
        keys.insert(edge.callee_proc_name.to_string());
        if let Some(key) = &edge.callee_proc_key {
            keys.insert(key.to_string());
        }
    }
    for name in NAMES {
        keys.insert(name.to_string());
    }
    for key in keys.iter().step_by(31) {
        let key = key.as_str();
        assert_eq!(new.edges_from(key), whole.edges_from(key), "{about}: {key}");
        assert_eq!(new.edges_to(key), whole.edges_to(key), "{about}: {key}");
        assert_eq!(new.exports(key), whole.exports(key), "{about}: {key}");
    }
    for trigram in ["дел", "нач", "пис", "сло", "ово", "тов", "быс", "ooo"] {
        assert_eq!(
            new.with_trigram(trigram),
            whole.with_trigram(trigram),
            "{about}: {trigram}"
        );
    }
    assert_eq!(new.trigrams_count(), whole.trigrams_count(), "{about}");
    assert!(
        new.sorted_direct_edges() == whole.sorted_direct_edges(),
        "{about}"
    );
    assert!(new.problem().is_none(), "{about}");
}

fn refresh(index: Index) -> Index {
    ci_index::refresh(index, &ci_index::default_options())
        .unwrap()
        .0
}

const FORM: &str = "Catalogs/Товары/Forms/Форма/Ext/Form/Module.bsl";
const OBJECT: &str = "Catalogs/Товары/Ext/ObjectModule.bsl";
const ORDINARY: &str = "Catalogs/Товары/Forms/Старая/Ext/Form/Module.bsl";
const FORM_BIN: &str = "Catalogs/Товары/Forms/Старая/Ext/Form.bin";
const GENERAL: &str = "CommonModules/Общий/Ext/Module.bsl";
const TOOLS: &str = "CommonModules/ОбщегоНазначения/Ext/Module.bsl";
const CALLER: &str = "CommonModules/Клиент/Ext/Module.bsl";
const EXTENSION: &str = "Extensions/Доп/CommonModules/Общий/Ext/Module.bsl";
const NESTED: &str = "CommonModules/Сбор/CommonModules/Общий/Ext/Module.bsl";
const GOODS: &str = "Catalogs/Товары.xml";
const SILENT: &str = "Catalogs/_/Ext/ObjectModule.bsl";
const GENERAL_XML: &str = "CommonModules/Общий.xml";
const EXTENSION_XML: &str = "Extensions/Доп/CommonModules/Общий.xml";

type Files<'a> = &'a [(&'a str, &'a str)];

/// Общий модуль `base`, который расширяет модуль `own`.
fn extended<'a>(own: &'a str, base: &'a str) -> [(&'a str, &'a str); 5] {
    let xml = "<MetaDataObject><CommonModule uuid=\"om\"><Properties><Name>Общий</Name>\
               </Properties></CommonModule></MetaDataObject>";
    [
        (EXTENSION_XML, xml),
        (GENERAL_XML, xml),
        (EXTENSION, own),
        (GENERAL, base),
        (
            "Extensions/Доп/Configuration.xml",
            "<MetaDataObject><Configuration><Properties><Name>Доп</Name></Properties>\
             <ChildObjects><CommonModule>Общий</CommonModule></ChildObjects></Configuration>\
             </MetaDataObject>",
        ),
    ]
}

fn procedure(name: &str, tail: &str, body: &str) -> String {
    format!("Процедура {name}(){tail}\n\t{body}\nКонецПроцедуры\n")
}

/// Проверяет переход между состояниями в обе стороны. Меняются только названные файлы, а
/// другие данные получает файл, которого правка не касалась.
fn follow(about: &str, before: Files, after: Files) {
    for (from, to) in [(before, after), (after, before)] {
        let folder = Folder::new();
        for number in 0..STEADY {
            let name = format!("CommonModules/Постоянный{number}/Ext/Module.bsl");
            folder.write(name.as_str(), steady_text(number).as_bytes());
        }
        folder.write("Configuration.xml", CONFIGURATION.as_bytes());
        for (name, text) in from {
            folder.write_module(name, text, "Начать");
        }
        let index = folder.index();
        let bsl = open(&index, &index.root);
        let mut reference = Reference::new();
        for (name, _) in from {
            if !to.iter().any(|(kept, _)| kept == name) {
                folder.remove(name);
            }
        }
        for (name, text) in to {
            if !from.contains(&(name, text)) {
                folder.write_module(name, text, "Начать");
            }
        }
        let index = refresh(index);
        let new = bsl.refreshed(&index).unwrap().unwrap();
        reference.compare(&new, &index, about);
        assert!(new.data() != &bsl.data().to_data(), "{about}");
    }
}

const CONFIGURATION: &str = "<MetaDataObject><Configuration><ChildObjects>\
    <Catalog>Товары</Catalog><CommonModule>Общий</CommonModule></ChildObjects></Configuration>\
    </MetaDataObject>";

#[test]
fn receivers_and_methods_of_other_files_are_followed() {
    let export = " Экспорт";
    let start = procedure("Начать", export, "");
    let other = procedure("Иное", export, "");
    let hidden = procedure("Иное", "", "");
    let own = procedure("Открыть", "", "Объект.Начать();");
    follow(
        "метод модуля объекта",
        &[(FORM, &own), (OBJECT, &other)],
        &[(FORM, &own), (OBJECT, &start)],
    );
    // Рядом с распакованным модулем появляется `Form.bin`: форма обычная, `ЭтотОбъект` теперь
    // объект, а не форма.
    let own = procedure("Открыть", "", "ЭтотОбъект.Начать();") + start.as_str();
    follow(
        "Form.bin рядом с распакованным модулем",
        &[(ORDINARY, &own), (OBJECT, &start)],
        &[(ORDINARY, &own), (OBJECT, &start), (FORM_BIN, &other)],
    );
    let form = "Старое/Form/Форма/Form.obj.bsl";
    let (first, second) = (
        "Старое/ExternalDataProcessor.obj.bsl",
        "Старое/ExternalReport.obj.bsl",
    );
    follow(
        "первый из двух модулей объекта",
        &[(form, &own), (first, &hidden), (second, &start)],
        &[(form, &own), (first, &other), (second, &start)],
    );
    // Имя перестаёт быть переменной формы, когда появляется такой общий модуль, хотя бы и без
    // экспортных процедур.
    for receiver in ["Общий", "МодульОбщий"] {
        let own = procedure("Открыть", "", format!("{receiver}.Начать();").as_str());
        follow(
            receiver,
            &[(FORM, &own), (OBJECT, &start), (GENERAL, &hidden)],
            &[(FORM, &own), (OBJECT, &start), (GENERAL, &other)],
        );
        follow(
            receiver,
            &[(FORM, &own), (OBJECT, &start)],
            &[(FORM, &own), (OBJECT, &start), (GENERAL, &hidden)],
        );
    }
    // Вызов метода неизвестного приёмника в граф не попадает.
    let own = procedure("Работа", "", "Общий.Чужое();");
    follow(
        "модуль без процедур",
        &[(CALLER, &own)],
        &[(CALLER, &own), (GENERAL, "// пусто\n")],
    );
    let own = procedure("Работа", "", "Массив.Добавить(1);");
    let add = procedure("Добавить", export, "");
    follow(
        "метод коллекции",
        &[(CALLER, &own), (GENERAL, &other)],
        &[(CALLER, &own), (GENERAL, &add)],
    );
    let own = procedure("Работа", "", "Сообщить(1);");
    let tell = procedure("Сообщить", "", "");
    follow(
        "функция платформы",
        &[(CALLER, &own), (GENERAL, &other)],
        &[(CALLER, &own), (GENERAL, &tell)],
    );
    // То же с именами в другом регистре: метод платформы, её функция и модуль менеджера.
    let own = procedure(
        "Работа",
        "",
        "МАССИВ.ДОБАВИТЬ(1); сообщить(1); СПРАВОЧНИКИ.товары.НАЧАТЬ();",
    );
    let all = format!("{add}{tell}");
    let manager = "Catalogs/Товары/Ext/ManagerModule.bsl";
    follow(
        "имена в другом регистре",
        &[(CALLER, &own), (GENERAL, &other), (manager, &other)],
        &[(CALLER, &own), (GENERAL, &all), (manager, &start)],
    );
    // Свой метод через `ЭтотОбъект`, а без него — метод модуля объекта.
    let own = procedure("Открыть", "", "ЭтотОбъект.начать(); ЭтаФорма.НАЧАТЬ();");
    let both = format!("{own}{start}");
    follow(
        "метод своего модуля",
        &[(FORM, &own), (OBJECT, &start)],
        &[(FORM, &both), (OBJECT, &start)],
    );
    let own = procedure("Работа", "", "Начать();");
    follow(
        "вторая тёзка",
        &[(CALLER, &own), (GENERAL, &start), (OBJECT, &other)],
        &[(CALLER, &own), (GENERAL, &start), (OBJECT, &start)],
    );
}

#[test]
fn modules_behind_factories_are_followed() {
    let start = procedure("Начать", " Экспорт", "");
    let own = procedure(
        "Работа",
        "",
        "М = ОбщегоНазначения.ОбщийМодуль(\"Общий\"); М.Начать();",
    );
    let two = FACTORY.replace("(Имя) Экспорт", "(Имя, Ещё) Экспорт");
    follow(
        "фабрика с двумя параметрами",
        &[(CALLER, &own), (GENERAL, &start), (TOOLS, FACTORY)],
        &[(CALLER, &own), (GENERAL, &start), (TOOLS, &two)],
    );
    follow(
        "вложенный модуль",
        &[(CALLER, &own), (GENERAL, &start), (TOOLS, FACTORY)],
        &[
            (CALLER, &own),
            (GENERAL, &start),
            (TOOLS, FACTORY),
            (NESTED, "// пусто\n"),
        ],
    );
}

#[test]
fn extensions_and_dump_are_followed() {
    let export = " Экспорт";
    let start = procedure("Начать", export, "");
    let other = procedure("Иное", export, "");
    let around = format!(
        "&Вместо(\"Начать\")\n{}",
        procedure("Доп_Начать", "", "ПродолжитьВызов();")
    );
    let after = around.replace("Вместо", "После");
    let retargeted = around.replace("\"Начать\"", "\"Иное\"");
    let pair = format!("{start}{other}");
    let scenarios: [(&str, [&str; 2], [&str; 2]); 5] = [
        ("исходный метод", [&around, &other], [&around, &start]),
        ("ещё один метод", [&around, &start], [&around, &pair]),
        ("перехватчик", [&other, &start], [&around, &start]),
        ("вид перехватчика", [&after, &start], [&around, &start]),
        ("цель перехватчика", [&retargeted, &pair], [&around, &pair]),
    ];
    for (about, [own, base], [new_own, new_base]) in scenarios {
        follow(about, &extended(own, base), &extended(new_own, new_base));
    }
    let whole = extended(&around, &start);
    for missing in 0..whole.len() {
        let mut before = whole.to_vec();
        let (name, _) = before.remove(missing);
        follow(name, &before, &whole);
    }
    let goods = |synonym: &str| {
        format!(
            "<MetaDataObject xmlns:v8=\"http://v8.1c.ru/8.3/data/core\"><Catalog uuid=\"g\">\
             <Properties><Name>Товары</Name><Synonym><v8:item><v8:lang>ru</v8:lang>\
             <v8:content>{synonym}</v8:content></v8:item></Synonym></Properties></Catalog>\
             </MetaDataObject>"
        )
    };
    let (one, two) = (goods("Номенклатура"), goods("Изделия"));
    follow(
        "синоним объекта",
        &[(GOODS, &one), (OBJECT, &start)],
        &[(GOODS, &two), (OBJECT, &start)],
    );
    // Имена из одного `_` слов не дают, их даёт синоним.
    let root = CONFIGURATION.replace("Товары", "_");
    let blank = goods("").replace("Товары", "_");
    let named = goods("Изделия").replace("Товары", "_");
    let silent = procedure("_", export, "");
    follow(
        "синоним у процедуры без слов",
        &[
            ("Configuration.xml", &root),
            ("Catalogs/_.xml", &blank),
            (SILENT, &silent),
        ],
        &[
            ("Configuration.xml", &root),
            ("Catalogs/_.xml", &named),
            (SILENT, &silent),
        ],
    );
}

/// Большой прогон: RENEWAL_SEEDS=200.
fn seeds() -> u64 {
    match std::env::var("RENEWAL_SEEDS") {
        Ok(text) => text.parse().unwrap(),
        Err(_) => 4,
    }
}

#[test]
fn random_edits_give_the_same_bytes() {
    let seeds = seeds();
    let (mut steps, mut small, mut restarts) = (0, 0, 0);
    for seed in 1..=seeds {
        let mut random = Random(seed * 104_729);
        let folder = start(&mut random);
        let mut index = folder.index();
        let mut bsl = open(&index, &index.root);
        let mut reference = Reference::new();
        reference.compare(&bsl, &index, "начало");
        for step in 0..20 {
            for _ in 0..random.below(4) {
                edit(&folder, &mut random);
            }
            index = refresh(index);
            let about = format!("семя {seed}, шаг {step}");
            if random.below(8) == 0 {
                // Перезапуск: несохранённое пропало, а файл от прошлого состояния.
                let stored = ci_bsl_store::Tables::open(&repo_file(&index.root, BSL_FILE));
                reference.words = match stored {
                    Ok(stored) => stored.enriched().unwrap(),
                    Err(_) => Vec::new(),
                };
                bsl = open(&index, &index.root);
                restarts += 1;
            } else if let Some(new) = bsl.refreshed(&index).unwrap() {
                bsl = new;
            }
            reference.compare(&bsl, &index, about.as_str());
            steps += 1;
            if random.below(6) == 0 {
                bsl = enrich(&bsl, &mut random);
                reference.words = bsl.data().enriched().unwrap();
                reference.compare(&bsl, &index, about.as_str());
            }
            if random.below(3) > 0 {
                bsl.save(&index).unwrap();
                assert!(bsl.is_stored(), "{about}");
                reference.compare(&bsl, &index, about.as_str());
                let file = repo_file(&index.root, BSL_CHANGES_FILE);
                small += usize::from(Path::new(&file).exists());
            }
        }
    }
    println!("шагов {steps}, записано одними изменениями {small}, перезапусков {restarts}");
    assert!(steps >= 80 && small > 20 && restarts > 5);
}

/// `enrich` в другом процессе пишет слова вместе с данными, какими застал их в начале, а папка
/// с тех пор меняется.
#[test]
fn words_of_another_process_give_the_same_bytes() {
    let (mut taken, mut lost) = (0, 0);
    for seed in 1..=seeds() {
        let mut random = Random(seed * 15_485_863);
        let folder = start(&mut random);
        let first = folder.index();
        let mut writer = open(&first, &first.root);
        writer.save(&first).unwrap();
        let mut index = first.clone();
        let mut reader = open(&index, &index.root);
        let mut reference = Reference::new();
        for step in 0..12 {
            for _ in 0..random.below(3) {
                edit(&folder, &mut random);
            }
            index = refresh(index);
            if let Some(new) = reader.refreshed(&index).unwrap() {
                reader = new;
            }
            for _ in 0..8 {
                writer = enrich(&writer, &mut random);
            }
            writer.save(&first).unwrap();
            let about = format!("семя {seed}, шаг {step}");
            if let Some(new) = reader.with_new_words(&index).unwrap() {
                reader = new;
                taken += 1;
            }
            for row in writer.data().enriched().unwrap() {
                // Слова процедуры, которой уже нет, не берутся.
                let (path, name) = row.proc_key.as_str().rsplit_once("::").unwrap();
                let is_alive = index.find(path).is_some_and(|at| {
                    let rows = index.rows(at);
                    rows.functions.iter().any(|row| row.name.as_str() == name)
                });
                assert_eq!(reader.terms().contains(&row), is_alive, "{about}");
                lost += usize::from(!is_alive);
            }
            reference.words = reader.data().enriched().unwrap();
            reference.compare(&reader, &index, about.as_str());
        }
    }
    println!("слова взяты {taken} раз, не взято для пропавших процедур {lost}");
    assert!(taken > 40 && lost > 0);
}
