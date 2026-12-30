//! То, чем пользуется сервер: список инструментов, вызовы, привязки.

use ci_bsl::Bsl;
use ci_json::Json;
use ci_tools::Limits;
use ci_tools::bindings::Bindings;
use common::{Folder, MODULE, args};
use std::collections::BTreeSet;

mod common;

/// Порядок `tools/list` у `bsl-indexer serve`.
const NAMES: [&str; 17] = [
    "bsl_sql",
    "find_data_path",
    "find_path_bsl",
    "find_references",
    "get_data_links",
    "get_dcs_schema",
    "get_event_subscriptions",
    "get_form_handlers",
    "get_line_context",
    "get_node_structure",
    "get_object_profile",
    "get_object_structure",
    "get_register_writers",
    "get_role_rights",
    "posting_map",
    "query_call_sites",
    "search_terms",
];

#[test]
fn seventeen_tools() {
    let mut names = Vec::new();
    for spec in ci_bsl::specs() {
        assert!(!spec.description.is_empty() && spec.input_schema.get("type").is_some());
        names.push(spec.name);
    }
    assert_eq!(names, NAMES);
}

#[test]
fn snapshot_is_shared_between_threads() {
    fn check<T: Send + Sync + 'static>() {}
    check::<Bsl>();
}

fn ask(folder: &Folder, name: &str, text: &str) -> Option<Json> {
    let index = folder.index();
    let bsl = common::open(&index, &index.root);
    let reply = ci_bsl::call("r", &index, &bsl, name, &args(text), &Limits::standard())?;
    assert!(!reply.is_error, "{}", reply.text);
    Some(Json::parse(&reply.text).unwrap())
}

#[test]
fn collectors_see_each_other() {
    let folder = Folder::sample();
    let index = folder.index();
    let bsl = common::open(&index, &index.root);
    let data = bsl.data();
    // Схема общего макета находится по строке CommonTemplate, которую пишет ci_bsl_meta.
    assert!(
        data.objects()
            .iter()
            .any(|object| object.full_name == "CommonTemplate.Sales")
    );
    assert_eq!(data.dcs_schemas().len(), 1);
    assert_eq!(
        data.dcs_schemas()[0].template_full_name,
        "CommonTemplate.Sales"
    );
    // Рёбра формы и подписки граф берёт из таблиц ci_bsl_parts.
    for call_type in ["direct", "form_event", "subscription"] {
        assert!(
            data.call_graph()
                .iter()
                .any(|edge| edge.call_type.as_str() == call_type),
            "{call_type}"
        );
    }
    let mut modules = bsl.modules().iter();
    let module = modules
        .find(|module| module.code_path.as_deref() == Some(MODULE))
        .unwrap();
    assert_eq!(module.config_version.as_deref(), Some("aa11"));
}

#[test]
fn bound_tools_know_about_the_platform() {
    let folder = Folder::sample();
    // Процедуру вызывает только подписка: без привязок ответ был бы пустым.
    let answer = ask(
        &folder,
        "get_callers",
        "{\"function_name\":\"OnOrderWrite\"}",
    )
    .unwrap();
    assert!(
        answer.to_text().contains("\"kind\":\"subscription\""),
        "{}",
        answer.to_text()
    );
    let answer = ask(
        &folder,
        "get_callers",
        "{\"function_name\":\"ProcessOrder\"}",
    )
    .unwrap();
    assert!(
        answer.to_text().contains("ObjectModule.bsl"),
        "{}",
        answer.to_text()
    );
}

#[test]
fn other_calls_go_to_ci_tools() {
    let folder = Folder::sample();
    assert!(ask(&folder, "health", "{}").is_none());
    assert!(ask(&folder, "get_stats", "{}").is_none());
    assert!(ask(&folder, "нет такого", "{}").is_none());
    // Набор репозиториев собирает сервер.
    assert!(ask(&folder, "grep_code", "{\"repos\":[\"r\"],\"regex\":\"x\"}").is_none());
}

#[test]
fn bindings_are_available_outside() {
    let folder = Folder::sample();
    let index = folder.index();
    let bsl = common::open(&index, &index.root);
    let repo = bsl.bindings("r", &index);
    assert_eq!(repo.declarative_callers(&index, "OnOrderWrite").len(), 1);
    assert_eq!(repo.qualified_callers(&index, "ProcessOrder").len(), 2);
}

/// Выгрузка, у которой имена папок записаны так, как их пишет `spell`. Внутри файлов имена
/// всегда собранные: так их пишет 1С.
fn spelled(spell: fn(&str) -> String) -> Folder {
    let object = |kind: &str, name: &str, rest: &str| {
        format!(
            "<MetaDataObject xmlns:v8=\"v8\"><{kind} uuid=\"1\"><Properties><Name>{name}</Name>\
             <Synonym><v8:item><v8:lang>ru</v8:lang><v8:content>{name} мой</v8:content></v8:item>\
             </Synonym></Properties><ChildObjects>{rest}</ChildObjects></{kind}></MetaDataObject>"
        )
    };
    let attribute = "<Attribute uuid=\"2\"><Properties><Name>Йодный</Name><Type>\
                     <v8:Type>cfg:CatalogRef.Йод</v8:Type></Type></Properties></Attribute>";
    let procedure =
        |name: &str, body: &str| format!("Процедура {name}() Экспорт\n{body}\nКонецПроцедуры\n");
    let notify = "\tА = Новый ОписаниеОповещения(\"Записать\", Общий);\n\tСправочники.Йод.Найти();";
    let mut files = vec![
        ("Configuration.xml", object("Configuration", "Проба", "")),
        ("Catalogs/Ёлка.xml", object("Catalog", "Ёлка", attribute)),
        ("Catalogs/Йод.xml", object("Catalog", "Йод", "")),
        (
            "CommonModules/Общий.xml",
            object("CommonModule", "Общий", ""),
        ),
        ("Catalogs/Ёлка/Forms/Моя.xml", object("Form", "Моя", "")),
        (
            "Catalogs/Ёлка/Forms/Моя/Ext/Form.xml",
            "<Form><Events><Event name=\"OnOpen\">ПриОткрытии</Event></Events></Form>".to_string(),
        ),
        (
            "Catalogs/Ёлка/Forms/Моя/Ext/Form/Module.bsl",
            procedure("ПриОткрытии", "\tОбщий.Записать();"),
        ),
        (
            "Catalogs/Ёлка/Ext/ManagerModule.bsl",
            procedure("Обновить", notify),
        ),
        (
            "Catalogs/Йод/Ext/ManagerModule.bsl",
            procedure("Найти", "\tСправочники.Ёлка.Обновить();"),
        ),
        (
            "CommonModules/Общий/Ext/Module.bsl",
            procedure("Записать", "\tСправочники.Йод.Найти();"),
        ),
    ];
    let refs = "<Content><Item>Catalog.Йод</Item><Object>Catalog.Йод</Object></Content>";
    for (path, kind, name) in [
        ("Subsystems/Йога.xml", "Subsystem", "Йога"),
        ("Subsystems/Йога/Subsystems/Ёмкая.xml", "Subsystem", "Ёмкая"),
        ("FunctionalOptions/Йота.xml", "FunctionalOption", "Йота"),
        ("ExchangePlans/Ёмкий.xml", "ExchangePlan", "Ёмкий"),
        ("Roles/Йод.xml", "Role", "Йод"),
        ("Catalogs/Ёлка/Templates/Ёмкий.xml", "Template", "Ёмкий"),
        ("Extensions/Ёж/Configuration.xml", "Configuration", "Ёж"),
        ("Extensions/Ёж/Catalogs/Йод.xml", "Catalog", "Йод"),
        ("epf/Ёж.xml", "ExternalDataProcessor", "Ёж"),
        ("epf/Ёж/Forms/Йота.xml", "Form", "Йота"),
    ] {
        files.push((
            path,
            object(kind, name, "").replace("<Properties>", format!("<Properties>{refs}").as_str()),
        ));
    }
    files.extend([
        (
            "ExchangePlans/Ёмкий/Ext/Content.xml",
            "<ExchangePlanContent><Item><Metadata>Catalog.Йод</Metadata></Item></ExchangePlanContent>"
                .to_string(),
        ),
        (
            "DefinedTypes/Йота.xml",
            object("DefinedType", "Йота", "").replace(
                "<Properties>",
                "<Properties><Type><v8:Type>cfg:CatalogRef.Йод</v8:Type></Type>",
            ),
        ),
        ("Roles/Йод/Ext/Rights.xml", rights("Йод")),
        (
            "EventSubscriptions/Ёмкая.xml",
            object("EventSubscription", "Ёмкая", "").replace(
                "<Properties>",
                "<Properties><Source><v8:Type>cfg:CatalogObject.Йод</v8:Type></Source>\
                 <Event>OnWrite</Event><Handler>CommonModule.Общий.Записать</Handler>",
            ),
        ),
        (
            "Catalogs/Ёлка/Commands/Йота/Ext/CommandModule.bsl",
            procedure("ОбработкаКоманды", "\tОбщий.Записать();"),
        ),
        (
            "Extensions/Ёж/Catalogs/Йод/Ext/ManagerModule.bsl",
            procedure("Ёж_Найти", "\tОбщий.Записать();").replace("Проц", "&После(\"Найти\")\nПроц"),
        ),
        (
            "epf/Ёж/Forms/Йота/Ext/Form/Module.bsl",
            procedure("ПриОткрытии", "\tОбщий.Записать();"),
        ),
        ("epf/Ёж/Ext/ObjectModule.bsl", procedure("Всё", "")),
    ]);
    written(&files, spell)
}

fn rights(name: &str) -> String {
    format!(
        "<Rights><setForNewObjects>true</setForNewObjects><object><name>Catalog.{name}</name>\
         <right><name>Read</name><value>true</value></right><right><name>Delete</name>\
         <value>false</value></right></object></Rights>"
    )
}

fn written(files: &[(&str, String)], spell: fn(&str) -> String) -> Folder {
    let folder = Folder::new();
    for (path, text) in files {
        folder.write(spell(path).as_str(), text.as_bytes());
    }
    folder
}

/// То же для проекта 1C:EDT.
fn spelled_project(spell: fn(&str) -> String) -> Folder {
    let object = |kind: &str, name: &str, body: &str| {
        format!(
            "<?xml version=\"1.0\"?><mdclass:{kind} xmlns:mdclass=\"m\" uuid=\"1\"><name>{name}</name>\
             <synonym><key>ru</key><value>{name} мой</value></synonym>{body}</mdclass:{kind}>"
        )
    };
    let procedure =
        |name: &str, body: &str| format!("Процедура {name}() Экспорт\n{body}\nКонецПроцедуры\n");
    let attribute =
        "<attributes><name>Йодный</name><type><types>CatalogRef.Йод</types></type></attributes>";
    let content = "<content>Catalog.Йод</content>";
    let files = [
        (
            "src/Configuration/Configuration.mdo",
            object("Configuration", "Проба", ""),
        ),
        (
            "src/Catalogs/Ёлка/Ёлка.mdo",
            object(
                "Catalog",
                "Ёлка",
                format!(
                    "{attribute}<forms><name>Моя</name></forms>\
                <templates><name>Ёмкий</name></templates>"
                )
                .as_str(),
            ),
        ),
        ("src/Catalogs/Йод/Йод.mdo", object("Catalog", "Йод", "")),
        (
            "src/Catalogs/Ёлка/Forms/Моя/Form.form",
            "<form:Form xmlns:form=\"f\"><handlers><event>OnOpen</event><name>ПриОткрытии</name>\
             </handlers></form:Form>"
                .to_string(),
        ),
        (
            "src/Catalogs/Ёлка/Forms/Моя/Module.bsl",
            procedure("ПриОткрытии", "\tОбщий.Записать();"),
        ),
        (
            "src/Catalogs/Ёлка/ManagerModule.bsl",
            procedure("Обновить", "\tСправочники.Йод.Найти();"),
        ),
        (
            "src/Catalogs/Йод/ManagerModule.bsl",
            procedure("Найти", "\tСправочники.Ёлка.Обновить();"),
        ),
        (
            "src/CommonModules/Общий/Общий.mdo",
            object("CommonModule", "Общий", ""),
        ),
        (
            "src/CommonModules/Общий/Module.bsl",
            procedure("Записать", "\tСправочники.Йод.Найти();"),
        ),
        (
            "src/CommonForms/Йота/Йота.mdo",
            object("CommonForm", "Йота", ""),
        ),
        (
            "src/CommonForms/Йота/Form.form",
            "<form:Form xmlns:form=\"f\"><handlers><event>OnOpen</event><name>ПриОткрытии</name>\
             </handlers></form:Form>"
                .to_string(),
        ),
        (
            "src/CommonForms/Йота/Module.bsl",
            procedure("ПриОткрытии", "\tОбщий.Записать();"),
        ),
        (
            "src/Subsystems/Йога/Йога.mdo",
            object("Subsystem", "Йога", content),
        ),
        (
            "src/Subsystems/Йога/Subsystems/Ёмкая/Ёмкая.mdo",
            object("Subsystem", "Ёмкая", content),
        ),
        (
            "src/FunctionalOptions/Йота/Йота.mdo",
            object("FunctionalOption", "Йота", content),
        ),
        (
            "src/ExchangePlans/Ёмкий/Ёмкий.mdo",
            object(
                "ExchangePlan",
                "Ёмкий",
                "<content><mdObject>Catalog.Йод</mdObject></content>",
            ),
        ),
        ("src/Roles/Йод/Йод.mdo", object("Role", "Йод", "")),
        ("src/Roles/Йод/Rights.rights", rights("Йод")),
        (
            "src/EventSubscriptions/Ёмкая/Ёмкая.mdo",
            object(
                "EventSubscription",
                "Ёмкая",
                "<source><types>CatalogObject.Йод</types></source><event>OnWrite</event>\
                 <handler>CommonModule.Общий.Записать</handler>",
            ),
        ),
    ];
    written(&files, spell)
}

/// Имена во всех таблицах от записи папок не зависят. Разными остаются только сами пути.
#[test]
fn folder_spelling_stays_in_paths() {
    for make in [spelled, spelled_project] {
        let (plain, spread) = (make(|text| text.to_string()), make(apart));
        let want = format!("{:#?}", ci_bsl::build(&plain.index()));
        assert!(want.contains("Catalog.Ёлка"));
        let mut have = format!("{:#?}", ci_bsl::build(&spread.index()))
            .replace("\\u{306}", "\u{306}")
            .replace("\\u{308}", "\u{308}");
        let index = plain.index();
        let mut paths: BTreeSet<&str> = BTreeSet::new();
        for file in &index.files {
            let mut path = file.path.as_str();
            paths.insert(path);
            while let Some((dir, _)) = path.rsplit_once('/') {
                if dir.contains('/') {
                    paths.insert(dir);
                }
                path = dir;
            }
        }
        // Сначала длинные: путь может быть началом или хвостом другого.
        let mut paths: Vec<&str> = paths.into_iter().collect();
        paths.sort_by_key(|path| std::cmp::Reverse(path.len()));
        for path in paths {
            have = have.replace(apart(path).as_str(), path);
        }
        for (one, two) in want.lines().zip(have.lines()) {
            assert_eq!(two, one);
        }
        assert_eq!(want.lines().count(), have.lines().count());
    }
}

/// Запись имён, как у папок с macOS.
fn apart(text: &str) -> String {
    text.replace('й', "и\u{306}")
        .replace('Й', "И\u{306}")
        .replace('ё', "е\u{308}")
        .replace('Ё', "Е\u{308}")
}

/// Папки с macOS бывают в разложенной форме Юникода, а имена в коде и в XML собранные. Ответы
/// от записи папок не зависят.
#[test]
fn folder_spelling_does_not_change_the_answers() {
    let (plain, spread) = (spelled(|text| text.to_string()), spelled(apart));
    let edges = "SELECT caller_proc_key, callee_proc_key FROM proc_call_graph ORDER BY 1, 2";
    let exports = "SELECT name, owner FROM exported_procs ORDER BY 1";
    for (tool, text, want) in [
        (
            "get_callers",
            r#"{"function_name":"Записать"}"#,
            "ПриОткрытии",
        ),
        (
            "get_callers",
            r#"{"function_name":"Записать"}"#,
            "callback_binding",
        ),
        (
            "get_callers",
            r#"{"function_name":"ПриОткрытии"}"#,
            "form_binding",
        ),
        ("get_callers", r#"{"function_name":"Обновить"}"#, "Найти"),
        (
            "find_path_bsl",
            r#"{"from":"ПриОткрытии","to":"Обновить"}"#,
            "\"found\":true",
        ),
        ("search_terms", r#"{"query":"ёлка"}"#, "елка"),
        (
            "get_form_handlers",
            r#"{"owner_full_name":"Catalog.Ёлка","form_name":"Моя"}"#,
            "ПриОткрытии",
        ),
        (
            "get_line_context",
            r#"{"path":"Catalogs/Ёлка/Ext/ManagerModule.bsl","line":2}"#,
            "Обновить",
        ),
        (
            "query_call_sites",
            r#"{"path":"Catalogs/Йод/Ext/ManagerModule.bsl"}"#,
            "Ёлка.Обновить",
        ),
        ("find_references", r#"{"object":"Catalog.Йод"}"#, "Йодный"),
        (
            "get_object_profile",
            r#"{"full_name":"Catalog.Ёлка"}"#,
            "Моя",
        ),
        ("bsl_sql", &format!("{{\"sql\":\"{edges}\"}}"), "Записать"),
        ("bsl_sql", &format!("{{\"sql\":\"{exports}\"}}"), "Общий"),
    ] {
        let one = ask(&plain, tool, text).unwrap().to_text();
        assert!(one.contains(want), "{tool} {text}: {one}");
        let two = ask(&spread, tool, text).unwrap().to_text();
        assert_eq!(ci_bsl_base::nfc::nfc(&two), one, "{tool} {text}");
    }
}

/// Рядом с выгрузкой лежат скрипты и страницы. Разборщик 1С их не читает, а ответ это говорит.
#[test]
fn only_modules_of_1c_are_parsed() {
    let folder = Folder::sample();
    folder.write(
        "tools/a.py",
        b"def ProcessOrder():\n    for x in y:\n        SaveOrder(x)\n",
    );
    folder.write(
        "tools/b.html",
        b"<style>a{color:rgb(1)}</style><script>go(1)</script>",
    );
    folder.write(
        "tools/c.os",
        "Процедура Тест()\n\tSaveOrder();\nКонецПроцедуры\n".as_bytes(),
    );
    folder.write("node_modules/d.txt", b"SaveOrder(1)");
    let found = |tool: &str, text: &str| ask(&folder, tool, text).unwrap().to_text();
    let all = found("query_call_sites", r#"{"callee":"SaveOrder"}"#);
    assert!(all.contains("tools/c.os") && !all.contains("a.py"), "{all}");
    let caller = found("query_call_sites", r#"{"caller":"ProcessOrder"}"#);
    assert!(!caller.contains("a.py"), "{caller}");
    for (path, kind) in [
        ("tools/a.py", "язык python"),
        ("tools/b.html", "язык html"),
        ("node_modules/d.txt", "расширение «txt»"),
    ] {
        let why = format!("«{path}» — не модуль 1С ({kind})");
        let sites = found("query_call_sites", &format!(r#"{{"path":"{path}"}}"#));
        assert!(sites.contains(&why), "{sites}");
        assert!(sites.contains(r#""count":0"#) && sites.contains(r#""files_candidates":0"#));
        for (tool, more) in [
            ("get_line_context", r#""line":1"#),
            ("get_node_structure", r#""name":"ProcessOrder""#),
        ] {
            let text = found(tool, &format!(r#"{{"path":"{path}",{more}}}"#));
            assert!(
                text.contains(&why) && text.contains("error"),
                "{tool}: {text}"
            );
        }
    }
    let node = found("get_node_structure", r#"{"name":"ProcessOrder"}"#);
    assert!(!node.contains("a.py"), "{node}");
}

/// Повреждён любой файл выгрузки: оборван между тегами или с метками слияния git. Данных по нему
/// меньше, чем в конфигурации, и об этом есть запись, где бы он ни лежал.
#[test]
fn every_damaged_description_leaves_a_mark() {
    for make in [spelled, spelled_project] {
        let folder = make(|text| text.to_string());
        assert_eq!(ci_bsl::build(&folder.index()).parse_issues, []);
        let mut silent = Vec::new();
        for file in &folder.index().files {
            let path = file.path.as_str();
            if path.ends_with(".bsl") {
                continue;
            }
            let text = String::from_utf8(std::fs::read(folder.path(path)).unwrap()).unwrap();
            let last = text.rfind("</").unwrap();
            let (middle, _) = text.match_indices('<').nth(3).unwrap_or((last, ""));
            let merged = text.replacen("><", ">\n<<<<<<< HEAD\n<", 1);
            for (how, broken) in [
                ("без конца", &text[..last]),
                ("середина", &text[..middle]),
                ("слияние", merged.as_str()),
                ("пусто", ""),
            ] {
                folder.write(path, broken.as_bytes());
                let data = ci_bsl::build(&folder.index());
                let is_marked = data.parse_issues.iter().any(|issue| issue.path == path)
                    || data.forms.iter().any(|form| {
                        let errors = form.parse_errors_json.as_deref().unwrap_or("");
                        errors.contains(path)
                    });
                // Пустое описание внешней обработки от постороннего файла не отличить.
                let is_unknown = path == "epf/Ёж.xml" && how == "пусто";
                if !is_marked && !is_unknown {
                    silent.push(format!("{path}: {how}"));
                }
            }
            folder.write(path, text.as_bytes());
        }
        assert_eq!(silent, Vec::<String>::new());
    }
}

/// Где повреждение видно в ответах: описание объекта, подписка, перечень объектов.
#[test]
fn damage_is_visible_in_the_answers() {
    let folder = Folder::sample();
    let cut = |path: &str| {
        let text = common::sample_text(path);
        folder.write(path, &text.as_bytes()[..text.rfind("</").unwrap()]);
    };
    cut("EventSubscriptions/OrderWrite.xml");
    let answer = ask(&folder, "get_event_subscriptions", "{}")
        .unwrap()
        .to_text();
    assert!(
        answer.contains(r#""complete":false"#) && answer.contains("файл повреждён"),
        "{answer}"
    );
    let card = r#"{"full_name":"EventSubscription.OrderWrite"}"#;
    let answer = ask(&folder, "get_object_structure", card)
        .unwrap()
        .to_text();
    assert!(answer.contains("parse_incomplete"), "{answer}");
    // Дальше места повреждения перечень не прочитан: объект есть, а в индексе его нет.
    let list = common::sample_text("Configuration.xml")
        .replace("<CommonModule>", "<<<<<<< HEAD\n<CommonModule>");
    folder.write("Configuration.xml", list.as_bytes());
    for (tool, key) in [
        ("get_object_structure", "full_name"),
        ("get_object_profile", "full_name"),
        ("get_role_rights", "object"),
    ] {
        let args = format!(r#"{{"{key}":"Catalog.Нет"}}"#);
        let answer = ask(&folder, tool, &args).unwrap().to_text();
        assert!(
            answer.contains("Перечень объектов неполон"),
            "{tool}: {answer}"
        );
    }
}
