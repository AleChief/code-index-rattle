//! Связи, обращения, подписки и права: внутренние тесты оригинала, выраженные через
//! ответ инструмента.

mod support;

use ci_bsl_tools::execute;
use ci_json::Json;
use ci_tools::Limits;
use std::collections::BTreeSet;
use support::Loader;

const LINKS: &str = "from_object from_path to_object link_kind is_universal to_object_key";

/// Строка связи для `Loader::rows`.
fn link(from: &str, path: &str, to: &str, kind: &str, is_universal: bool) -> String {
    format!(
        r#"["{from}","{path}","{to}","{kind}",{},"{}"]"#,
        is_universal as i64,
        to.to_lowercase()
    )
}

fn with_links(rows: &[String]) -> Loader {
    let mut loader = Loader::default();
    loader.rows("data_links", LINKS, &format!("[{}]", rows.join(",")));
    loader
}

/// Поле `result` ответа; строки таблиц добавляет `build`.
fn ask(build: &dyn Fn() -> Loader, tool: &str, args: &str) -> Json {
    let tables = build().finish("");
    let answer = execute(
        &tables.repo(),
        tool,
        &Json::parse(args).unwrap(),
        &Limits::standard(),
    )
    .unwrap();
    answer
        .get("result")
        .unwrap_or_else(|| panic!("{}", answer.to_text()))
        .clone()
}

fn at<'a>(value: &'a Json, path: &str) -> &'a Json {
    let mut value = value;
    for key in path.split('.') {
        let next = match key.parse::<usize>() {
            Ok(place) => value.as_array().and_then(|items| items.get(place)),
            Err(_) => value.get(key),
        };
        value = next.unwrap_or_else(|| panic!("нет {key} ({path}) в {}", value.to_text()));
    }
    value
}

fn size(value: &Json, path: &str) -> usize {
    at(value, path).as_array().unwrap().len()
}

fn number(value: &Json, path: &str) -> i64 {
    at(value, path).as_i64().unwrap()
}

fn flag(value: &Json, path: &str) -> bool {
    at(value, path).as_bool().unwrap()
}

fn column<'a>(value: &'a Json, path: &str, name: &str) -> Vec<&'a str> {
    let rows = at(value, path).as_array().unwrap();
    rows.iter()
        .map(|row| at(row, name).as_str().unwrap())
        .collect()
}

// ── get_data_links ────────────────────────────────────────────────────────

#[test]
fn walk_visits_every_edge_of_a_cycle_once() {
    let build = || {
        with_links(&[
            link("Catalog.A", "Б", "Catalog.B", "attr", false),
            link("Catalog.B", "В", "Catalog.C", "attr", false),
            link("Catalog.C", "А", "Catalog.A", "attr", false),
        ])
    };
    let result = ask(
        &build,
        "get_data_links",
        r#"{"object":"Catalog.A","direction":"out","depth":4}"#,
    );
    assert_eq!(size(&result, "out"), 3);
    let result = ask(
        &build,
        "get_data_links",
        r#"{"object":"Catalog.A","direction":"out","depth":2}"#,
    );
    assert_eq!(size(&result, "out"), 2);
    assert_eq!(number(&result, "out.1.depth"), 2);
    let result = ask(
        &build,
        "get_data_links",
        r#"{"object":"Catalog.A","direction":"in"}"#,
    );
    assert_eq!(column(&result, "in", "from_object"), ["Catalog.C"]);
}

#[test]
fn universal_target_is_not_expanded() {
    let build = || {
        with_links(&[
            link("Document.X", "Партнёр", "*CatalogRef", "attr", true),
            link("*CatalogRef", "Хвост", "Catalog.Z", "attr", false),
        ])
    };
    let result = ask(
        &build,
        "get_data_links",
        r#"{"object":"Document.X","direction":"out","depth":3}"#,
    );
    assert_eq!(size(&result, "out"), 1);
}

/// Обход остановлен пределом, но на глубине 1 полное число и счётчики по видам точные.
#[test]
fn capped_walk_of_depth_one_still_counts_every_kind() {
    let build = || {
        let mut rows = Vec::new();
        for n in 0..30 {
            let kind = match n {
                0..=19 => "attr",
                20..=27 => "tabular_attr",
                _ => "dimension",
            };
            let path = format!("Поле{n:02}");
            rows.push(link(
                "Catalog.Центр",
                &path,
                &format!("Catalog.Ц{n}"),
                kind,
                false,
            ));
        }
        with_links(&rows)
    };
    let args = r#"{"object":"Catalog.Центр","direction":"out","limit":1}"#;
    let result = ask(&build, "get_data_links", args);
    assert_eq!(size(&result, "out"), 1);
    assert_eq!(number(&result, "out_total"), 30);
    assert_eq!(number(&result, "out_by_kind.attr"), 20);
    assert_eq!(number(&result, "out_by_kind.tabular_attr"), 8);
    assert_eq!(number(&result, "out_by_kind.dimension"), 2);
    // Страница за десятикратным `limit` собирается, а не выходит пустой.
    let args = r#"{"object":"Catalog.Центр","direction":"out","limit":2,"offset":27}"#;
    assert_eq!(
        column(&ask(&build, "get_data_links", args), "out", "to_object"),
        ["Catalog.Ц27", "Catalog.Ц28"]
    );
}

#[test]
fn deep_walk_knows_whether_anything_follows_the_page() {
    let build = || {
        let mut rows = vec![link(
            "Catalog.Root",
            "Branch",
            "Catalog.Branch",
            "attr",
            false,
        )];
        for n in 0..10 {
            let path = format!("Field{n}");
            rows.push(link(
                "Catalog.Branch",
                &path,
                &format!("Catalog.Leaf{n}"),
                "attr",
                false,
            ));
        }
        with_links(&rows)
    };
    for (offset, has_more) in [(9, true), (10, false)] {
        let args = format!(
            r#"{{"object":"Catalog.Root","direction":"out","depth":2,"limit":1,"offset":{offset}}}"#
        );
        let result = ask(&build, "get_data_links", &args);
        assert_eq!(size(&result, "out"), 1);
        assert_eq!(
            flag(&result, "out_has_more"),
            has_more,
            "{}",
            result.to_text()
        );
    }
}

// ── find_references ───────────────────────────────────────────────────────

fn order_document(loader: &mut Loader, name: &str) {
    let row = format!(r#"[["Document.{name}","Document","{name}"]]"#);
    loader.rows("metadata_objects", "full_name meta_type name", &row);
}

/// Ссылка на реквизит объекта — ссылка на объект; ссылка объекта на свой член — нет.
#[test]
fn references_to_members_count_and_own_members_do_not() {
    let option = "functional_option_content";
    let build = || {
        let mut loader = with_links(&[
            link(
                "FunctionalOption.Целиком",
                "",
                "Document.Заявка",
                option,
                false,
            ),
            link(
                "FunctionalOption.Лимиты",
                "",
                "Document.Заявка.Attribute.Сумма",
                option,
                false,
            ),
            link(
                "FunctionalOption.Направления",
                "",
                "Document.Заявка.TabularSection.Расходы.Attribute.Направление",
                option,
                false,
            ),
            link(
                "Document.Заявка",
                "Основание",
                "Document.Заявка",
                "attr",
                false,
            ),
            link(
                "Document.Заявка",
                "Форма",
                "Document.Заявка.Form.Ф",
                "metadata_property",
                false,
            ),
            link(
                "FunctionalOption.Чужая",
                "",
                "Document.ЗаявкаНаОплату.Attribute.С",
                option,
                false,
            ),
            link(
                "FunctionalOption.Соседняя",
                "",
                "Document.Заявки.Attribute.Сумма",
                option,
                false,
            ),
            link(
                "FunctionalOption.Нижняя",
                "",
                "Document.Заявиа.Attribute.Сумма",
                option,
                false,
            ),
            link(
                "FunctionalOption.Дефис",
                "",
                "Document.Заявка-1",
                option,
                false,
            ),
        ]);
        order_document(&mut loader, "Заявка");
        loader
    };
    for name in ["Document.Заявка", "document.ЗАЯВКА", "Документ.Заявка"]
    {
        let result = ask(
            &build,
            "find_references",
            &format!(r#"{{"object":"{name}"}}"#),
        );
        assert_eq!(number(&result, "data_refs.total"), 4);
        assert_eq!(number(&result, "data_refs.by_link_kind.attr"), 1);
        assert_eq!(
            number(&result, "data_refs.by_link_kind.functional_option_content"),
            3
        );
        for row in at(&result, "data_refs.sample").as_array().unwrap() {
            // Ссылка на сам объект цели не называет.
            let target = row.get("to_object").and_then(|name| name.as_str());
            match at(row, "from_object").as_str().unwrap() {
                "FunctionalOption.Лимиты" => {
                    assert_eq!(target, Some("Document.Заявка.Attribute.Сумма"))
                }
                "FunctionalOption.Направления" => assert!(target.is_some()),
                _ => assert_eq!(target, None),
            }
        }
    }
    let args = r#"{"object":"Document.Заявка","section":"data_refs"}"#;
    assert_eq!(
        number(&ask(&build, "find_references", args), "items_total"),
        4
    );
}

#[test]
fn pages_of_references_keep_the_order() {
    let build = || {
        // Порядок источников обратен порядку видов ссылки.
        let mut loader = with_links(&[
            link(
                "Subsystem.А",
                "",
                "Document.Заявка",
                "subsystem_content",
                false,
            ),
            link("Task.Я", "", "Document.Заявка", "attr", false),
            link(
                "Subsystem.Б",
                "",
                "Document.Заявка.Attribute.Сумма",
                "subsystem_content",
                false,
            ),
            link(
                "Task.Ю",
                "",
                "Document.Заявка.Attribute.Сумма",
                "attr",
                false,
            ),
        ]);
        order_document(&mut loader, "Заявка");
        for (role, right) in [
            ("Б", "Read"),
            ("А", "Update"),
            ("В", "Edit"),
            ("А", "Read"),
            ("Б", "Delete"),
        ] {
            let row = format!(r#"[["{role}","Document.Заявка","{right}","document.заявка"]]"#);
            loader.rows(
                "role_rights",
                "role_name object_name right_name object_name_key",
                &row,
            );
        }
        loader
    };
    let result = ask(&build, "find_references", r#"{"object":"Document.Заявка"}"#);
    let order = ["Task.Я", "Subsystem.А", "Task.Ю", "Subsystem.Б"];
    assert_eq!(column(&result, "data_refs.sample", "from_object"), order);
    let args = r#"{"object":"Document.Заявка","section":"data_refs"}"#;
    assert_eq!(
        column(
            &ask(&build, "find_references", args),
            "items",
            "from_object"
        ),
        order
    );

    let args = r#"{"object":"Document.Заявка","section":"role_rights","offset":2}"#;
    let page = ask(&build, "find_references", args);
    assert_eq!(number(&page, "items_total"), 5);
    assert_eq!(column(&page, "items", "role_name"), ["Б", "Б", "В"]);
    assert_eq!(
        column(&page, "items", "right_name"),
        ["Delete", "Read", "Edit"]
    );
}

/// Одно место в коде бывает записано двумя видами: в выдаче остаётся более точный, а
/// счётчики считают строки.
#[test]
fn code_usages_show_one_row_per_place() {
    let build = || {
        let mut loader = Loader::default();
        order_document(&mut loader, "Валюты");
        for (file, line, kind) in [
            ("Forms/ПодборВалют.bsl", 47, "manager"),
            ("Forms/ПодборВалют.bsl", 47, "template_call_via_manager"),
            ("CommonModules/Х.bsl", 3, "picture"),
            ("CommonModules/Х.bsl", 3, "common_picture"),
            ("CommonModules/Х.bsl", 9, "manager"),
        ] {
            let row =
                format!(r#"[["Document.Валюты","document.валюты","{kind}","{file}",{line}]]"#);
            loader.rows(
                "metadata_code_usages",
                "object_ref object_ref_key usage_kind file_path line",
                &row,
            );
        }
        loader
    };
    let result = ask(&build, "find_references", r#"{"object":"Document.Валюты"}"#);
    assert_eq!(number(&result, "code_usages.total"), 5);
    assert_eq!(number(&result, "code_usages.by_usage_kind.manager"), 2);
    let mut kinds = column(&result, "code_usages.sample", "usage_kind");
    kinds.sort();
    assert_eq!(
        kinds,
        ["common_picture", "manager", "template_call_via_manager"]
    );

    // Курсор идёт по строкам таблицы: ни одно место не выпадает и не повторяется.
    let mut seen = Vec::new();
    let mut offset = 0;
    loop {
        let args = format!(
            r#"{{"object":"Document.Валюты","section":"code_usages","limit":1,"offset":{offset}}}"#
        );
        let page = ask(&build, "find_references", &args);
        assert_eq!(number(&page, "items_total"), 5);
        for row in at(&page, "items").as_array().unwrap() {
            seen.push((at(row, "file_path").to_text(), number(row, "line")));
        }
        if !flag(&page, "items_has_more") {
            break;
        }
        let next = number(&page, "items_next_offset");
        assert!(next > offset);
        offset = next;
    }
    assert_eq!(seen.len(), 3);
    assert_eq!(seen.iter().collect::<BTreeSet<_>>().len(), 3);
}

/// Составной тип, свёрнутый в `*Multiple`, прячет ссылки: об этом говорит подсказка.
#[test]
fn collapsed_types_are_mentioned() {
    for (target, is_collapsed) in [("*AnyRef", false), ("*Multiple", true)] {
        let build = || {
            let mut loader = with_links(&[link("Document.A", "Field", target, "attr", false)]);
            order_document(&mut loader, "Б");
            loader
        };
        let result = ask(&build, "find_references", r#"{"object":"Document.Б"}"#);
        let mark = result
            .get("collapsed_composites_in_repo")
            .and_then(|mark| mark.as_bool());
        assert_eq!(mark, if is_collapsed { Some(true) } else { None });
        if is_collapsed {
            assert!(at(&result, "hint").as_str().unwrap().contains("*Multiple"));
        }
    }
}

// ── get_event_subscriptions ───────────────────────────────────────────────

const SUBSCRIPTIONS: &str = "name event handler_module handler_proc sources_json owner";

fn subscriptions(count: usize) -> Loader {
    let mut loader = Loader::default();
    for n in 0..count {
        let row = format!(
            r#"[["Подписка_{n}","ПриЗаписи","CommonModule.Обмен","Обработчик{n}","[\"cfg:DocumentObject.ЗаказКлиента\",\"cfg:CatalogObject.Контрагенты\"]",""]]"#
        );
        loader.rows("event_subscriptions", SUBSCRIPTIONS, &row);
    }
    loader
}

#[test]
fn pages_of_subscriptions_cover_the_set() {
    let build = || subscriptions(97);
    let mut seen = Vec::new();
    let mut offset = 0;
    loop {
        let args = format!(r#"{{"offset":{offset},"max_response_bytes":6000}}"#);
        let page = ask(&build, "get_event_subscriptions", &args);
        let names = column(&page, "subscriptions", "name");
        assert!(!names.is_empty() && names.len() <= 50);
        seen.extend(names.iter().map(|name| name.to_string()));
        assert_eq!(number(&page, "subscriptions_total"), 97);
        if !flag(&page, "subscriptions_has_more") {
            break;
        }
        offset = seen.len();
    }
    assert_eq!(seen.len(), 97);
    assert_eq!(seen.iter().collect::<BTreeSet<_>>().len(), 97);
    let page = ask(&build, "get_event_subscriptions", r#"{"limit":10}"#);
    assert_eq!(size(&page, "subscriptions"), 10);
    let page = ask(&build, "get_event_subscriptions", r#"{"offset":99}"#);
    assert_eq!(size(&page, "subscriptions"), 0);
    assert!(!flag(&page, "subscriptions_has_more"));
}

#[test]
fn source_is_accepted_in_every_spelling() {
    let build = || subscriptions(1);
    for (source, count) in [
        ("Document.ЗаказКлиента", 1),
        ("DocumentObject.ЗаказКлиента", 1),
        ("ЗаказКлиента", 1),
        ("cfg:Document.ЗаказКлиента", 1),
        ("documentobject.заказклиента", 1),
        ("Catalog.Контрагенты", 1),
        ("Document.ЗаказПоставщику", 0),
        ("Catalog.ЗаказКлиента", 0),
        ("Заказ", 0),
    ] {
        let args = format!(r#"{{"source":"{source}"}}"#);
        let page = ask(&build, "get_event_subscriptions", &args);
        assert_eq!(size(&page, "subscriptions"), count, "{source}");
    }
}

// ── get_role_rights ───────────────────────────────────────────────────────

fn clerk() -> Loader {
    let mut loader = Loader::default();
    let rights = r#"[["Clerk","Catalog.Z","Read","catalog.z"],["Clerk","Catalog.A","Read","catalog.a"],
        ["Clerk","Catalog.A","Insert","catalog.a"],["OtherRole","Catalog.B","Read","catalog.b"]]"#;
    loader.rows(
        "role_rights",
        "role_name object_name right_name object_name_key",
        rights,
    );
    let details = r#"[["Clerk","Catalog.A","Read",1,"catalog.a"],["Clerk","Catalog.A","Delete",0,"catalog.a"],
        ["Clerk","Catalog.M","Read",0,"catalog.m"]]"#;
    let columns = "role_name object_name right_name granted object_name_key";
    loader.rows("role_rights_details", columns, details);
    loader
}

/// Права, ограничения и запреты одного объекта лежат на одной странице.
#[test]
fn page_of_a_role_keeps_an_object_together() {
    for (offset, object, rights, denied, has_more) in [
        (
            0,
            "Catalog.A",
            r#"["Insert","Read"]"#,
            r#"["Delete"]"#,
            true,
        ),
        (1, "Catalog.M", "[]", r#"["Read"]"#, true),
        (2, "Catalog.Z", r#"["Read"]"#, "", false),
    ] {
        let args = format!(r#"{{"role":"Role.Clerk","limit":1,"offset":{offset}}}"#);
        let page = ask(&clerk, "get_role_rights", &args);
        assert_eq!(column(&page, "objects", "object"), [object]);
        assert_eq!(at(&page, "objects.0.rights").to_text(), rights);
        let denials = at(&page, "role_explicit_denials").as_array().unwrap();
        assert_eq!(denials.len(), if denied.is_empty() { 0 } else { 1 });
        if let Some(denial) = denials.first() {
            assert_eq!(at(denial, "rights").to_text(), denied);
        }
        assert_eq!(flag(&page, "objects_has_more"), has_more);
    }
    let args = format!(r#"{{"role":"Clerk","limit":1,"offset":{}}}"#, i64::MAX);
    assert_eq!(size(&ask(&clerk, "get_role_rights", &args), "objects"), 0);
}

/// Прореженная страница потеряла бы объекты: следующая начинается уже после них.
#[test]
fn page_of_a_role_is_whole_or_refused() {
    let build = || {
        let mut loader = Loader::default();
        for number in 100..200 {
            let row = format!(r#"[["Clerk","Catalog.N{number}","Read","catalog.n{number}"]]"#);
            let columns = "role_name object_name right_name object_name_key";
            loader.rows("role_rights", columns, &row);
        }
        loader
    };
    let tables = build().finish("");
    let mut limits = Limits::standard();
    limits.response_bytes = 1500;
    for (page, cuts_lists, is_refused, is_cut) in [
        (r#","limit":100"#, true, true, false),
        (r#","offset":0"#, true, true, false),
        (r#","limit":5"#, true, false, false),
        ("", true, false, true),
        (r#","limit":100"#, false, false, false),
    ] {
        limits.cut_lists.clear();
        if cuts_lists {
            limits.cut_lists.push("get_role_rights".to_string());
        }
        let args = Json::parse(&format!(r#"{{"role":"Clerk"{page}}}"#)).unwrap();
        let answer = execute(&tables.repo(), "get_role_rights", &args, &limits).unwrap();
        let result = answer.get("result").unwrap();
        let error = result.get("error").and_then(|error| error.as_str());
        let expected = "Страница прав роли превышает лимит размера ответа.";
        assert_eq!(error, is_refused.then_some(expected), "{page}");
        assert_eq!(answer.get("response_truncated").is_some(), is_cut, "{page}");
    }
}

#[test]
fn page_of_a_role_is_validated() {
    for args in [
        r#"{"role":"Clerk","limit":0}"#,
        r#"{"role":"Clerk","limit":101}"#,
        r#"{"role":"Clerk","offset":-1}"#,
        r#"{"role":"Clerk","offset":"1"}"#,
        r#"{"object":"Catalog.A","limit":1}"#,
    ] {
        let result = ask(&clerk, "get_role_rights", args);
        assert!(
            result.get("error").is_some(),
            "{args}: {}",
            result.to_text()
        );
    }
}

#[test]
fn object_is_accepted_under_every_key_and_in_russian() {
    for (key, value, name) in [
        ("object", "Catalog.A", "Catalog.A"),
        ("object_name", "Справочник.A", "Catalog.A"),
        (
            "full_name",
            "Справочник.Организации.Реквизит.ИНН",
            "Catalog.Организации.Attribute.ИНН",
        ),
        (
            "name",
            "Справочник.Н.ТабличнаяЧасть.Цены.Реквизит.Цена",
            "Catalog.Н.TabularSection.Цены.Attribute.Цена",
        ),
        (
            "object",
            "РегистрСведений.К.Измерение.Валюта",
            "InformationRegister.К.Dimension.Валюта",
        ),
        (
            "object",
            "РегистрСведений.К.Ресурс.Курс",
            "InformationRegister.К.Resource.Курс",
        ),
        (
            "object",
            "Документ.З.Команда.Печать",
            "Document.З.Command.Печать",
        ),
        (
            "object",
            "WebСервис.О.Операция.Получить",
            "WebService.О.Operation.Получить",
        ),
        (
            "object",
            "HTTPСервис.О.ШаблонURL.Данные.Метод.Получить",
            "HTTPService.О.URLTemplate.Данные.Method.Получить",
        ),
        (
            "object",
            "Подсистема.П.Подсистема.Опт",
            "Subsystem.П.Subsystem.Опт",
        ),
        // Имя, совпавшее с названием вида, остаётся именем.
        (
            "object",
            "Справочник.Реквизит.Реквизит.Команда",
            "Catalog.Реквизит.Attribute.Команда",
        ),
    ] {
        let result = ask(
            &clerk,
            "get_role_rights",
            &format!(r#"{{"{key}":"{value}"}}"#),
        );
        assert_eq!(
            at(&result, "object").as_str(),
            Some(name),
            "{}",
            result.to_text()
        );
    }
    for role in ["Роль.Clerk", "роль.Clerk", "ROLE.Clerk", "Clerk"] {
        let result = ask(
            &clerk,
            "get_role_rights",
            &format!(r#"{{"role":"{role}"}}"#),
        );
        assert_eq!(at(&result, "role").as_str(), Some("Clerk"), "{role}");
    }
}

/// Раздел `[cap]` настроек: длинные списки укорачиваются только у названных инструментов.
#[test]
fn long_lists_are_cut_by_settings() {
    let mut rows = Vec::new();
    for number in 0..80 {
        rows.push(link(
            &format!("Document.Д{number}"),
            "Реквизит.Склад",
            "Catalog.Склады",
            "attr",
            false,
        ));
    }
    let tables = with_links(&rows).finish("");
    // Свой предел запроса отпускает страницу, и ответ укорачивает уже настройка.
    let args = r#"{"object": "Catalog.Склады", "limit": 80, "max_response_bytes": 100000}"#;
    let args = Json::parse(args).unwrap();
    let mut limits = Limits::standard();
    limits.response_bytes = 2_000;
    let is_cut = |limits: &Limits| {
        let answer = execute(&tables.repo(), "find_references", &args, limits).unwrap();
        answer.get("response_truncated").is_some()
    };
    assert!(is_cut(&limits));
    limits.cut_lists = Vec::new();
    assert!(!is_cut(&limits));
    limits.cut_lists = vec!["search_terms".to_string()];
    assert!(!is_cut(&limits));
    limits.cut_lists = vec!["find_references".to_string()];
    assert!(is_cut(&limits));
    limits.response_bytes = 0;
    assert!(!is_cut(&limits));
}

/// После минуса SQLite ждёт колонку и незнакомую называет сразу, не дожидаясь двоеточия.
/// Тексты ошибок сняты с оригинала 1.29.1.
#[test]
fn search_terms_names_the_unknown_column_after_a_minus() {
    let tables = with_links(&[]).finish("");
    for (query, reason) in [
        ("(common - версии", "no such column: версии"),
        ("-\"версии\" OR модуль", "no such column: версии"),
        ("- (модуль)", "fts5: syntax error near \"(\""),
        ("общий -версии \"незакрыта", "unterminated string"),
    ] {
        let args = Json::Object(vec![("query".to_string(), Json::text(query))]);
        let answer = execute(&tables.repo(), "search_terms", &args, &Limits::standard()).unwrap();
        let want = format!("FTS-запрос '{query}' отвергнут: {reason}");
        assert_eq!(at(&answer, "result.error").as_str(), Some(want.as_str()));
    }
}
