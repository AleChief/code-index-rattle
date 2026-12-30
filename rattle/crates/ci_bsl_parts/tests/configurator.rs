//! Таблицы по выгрузке Конфигуратора. Раскладки и ожидания — из
//! `index_extras/tests.rs` и `tests/event_subscriptions.rs`.

use common::{Repo, links, pairs};

mod common;

const EMPTY_CONFIG: &str =
    "<MetaDataObject><Configuration><ChildObjects/></Configuration></MetaDataObject>";

/// Имя файла в форме NFD, в которой его отдаёт macOS.
#[test]
fn decomposed_folder_name() {
    let mut repo = Repo::new();
    repo.write("Configuration.xml", EMPTY_CONFIG);
    repo.write(
        "Documents/Тестовыи\u{306}Документ/Forms/ФормаДокумента/Ext/Form.xml",
        r#"<Form><Events><Event name="ПриОткрытии">ПриОткрытии</Event></Events></Form>"#,
    );
    let data = repo.collect();
    assert_eq!(data.forms.len(), 1);
    assert_eq!(data.forms[0].owner_full_name, "Documents.ТестовыйДокумент");
    // Путь файла остаётся как на диске.
    assert_eq!(
        data.forms[0].source_paths_json,
        "[\"Documents/Тестовыи\u{306}Документ/Forms/ФормаДокумента/Ext/Form.xml\"]"
    );
}

fn subscription(name: &str, source: &str, handler: &str) -> String {
    format!(
        r#"<MetaDataObject xmlns:v8="urn:v8"><EventSubscription><Properties>
        <Name>{name}</Name><Source>{source}</Source>
        <Event>OnWrite</Event><Handler>{handler}</Handler></Properties></EventSubscription></MetaDataObject>"#
    )
}

/// Одноимённые подписки основной конфигурации и расширения не смешиваются.
#[test]
fn subscriptions_belong_to_their_area() {
    let mut repo = Repo::new();
    let source = "<v8:TypeSet>cfg:DocumentObject</v8:TypeSet>";
    for (area, module) in [("src/cfe/Feature", "Extension"), ("src/cf", "Base")] {
        repo.write(&format!("{area}/Configuration.xml"), "<Configuration/>");
        repo.write(
            &format!("{area}/EventSubscriptions/Same.xml"),
            &subscription("Same", source, &format!("{module}.Proc")),
        );
    }
    let data = repo.collect();
    let rows: Vec<(&str, &str, &str)> = data
        .subscriptions
        .iter()
        .map(|row| {
            (
                row.owner.as_str(),
                row.handler_module.as_str(),
                row.source_path.as_str(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("src/cf", "Base", "src/cf/EventSubscriptions/Same.xml"),
            (
                "src/cfe/Feature",
                "Extension",
                "src/cfe/Feature/EventSubscriptions/Same.xml"
            ),
        ]
    );
    let row = &data.subscriptions[0];
    assert_eq!(row.event, "ПриЗаписи");
    assert_eq!(row.sources_json.as_deref(), Some("[]"));
    assert_eq!(row.type_sets_json, "[\"cfg:DocumentObject\"]");
    assert_eq!(row.warnings_json, "[]");
    assert!(!row.adopted);
}

/// Подписка находится и без `Configuration.xml` рядом.
#[test]
fn subscription_without_a_configuration() {
    let mut repo = Repo::new();
    let source = "<Type><v8:Type>cfg:DocumentRef.X</v8:Type></Type>";
    repo.write(
        "EventSubscriptions/MySub.xml",
        &subscription("MySub", source, "МойМодуль.МойОбработчик"),
    );
    let data = repo.collect();
    assert_eq!(data.subscriptions.len(), 1);
    let row = &data.subscriptions[0];
    assert_eq!(
        (
            row.name.as_str(),
            row.handler_module.as_str(),
            row.handler_proc.as_str()
        ),
        ("MySub", "МойМодуль", "МойОбработчик")
    );
    assert_eq!(row.owner, "");
}

#[test]
fn defined_types_of_subscriptions() {
    let mut repo = Repo::new();
    repo.write("src/cf/Configuration.xml", EMPTY_CONFIG);
    repo.write(
        "src/cf/DefinedTypes/Outer.xml",
        r#"<MetaDataObject xmlns:v8="urn:v8"><DefinedType><Properties><Name>Outer</Name><Type>
        <v8:TypeSet>cfg:DefinedType.Inner</v8:TypeSet><v8:Type>cfg:DocumentObject.Заказ</v8:Type>
        </Type></Properties></DefinedType></MetaDataObject>"#,
    );
    repo.write(
        "src/cf/DefinedTypes/Рваный.xml",
        "<MetaDataObject><DefinedType><Type></X>",
    );
    let data = repo.collect();
    assert_eq!(data.subscription_types.len(), 2);
    let row = &data.subscription_types[0];
    assert_eq!((row.owner.as_str(), row.name.as_str()), ("src/cf", "Outer"));
    assert_eq!(
        row.types_json,
        "{\"sources\":[\"cfg:DocumentObject.Заказ\"],\
         \"type_sets\":[\"cfg:DefinedType.Inner\"],\"warnings\":[]}"
    );
    let broken = &data.subscription_types[1].types_json;
    assert!(
        broken.contains("определяемый тип Рваный не прочитан (src/cf/DefinedTypes/Рваный.xml): "),
        "{broken}"
    );
}

#[test]
fn form_of_a_document() {
    let mut repo = Repo::new();
    repo.write(
        "Documents/Реализация/Forms/ФормаДокумента/Ext/Form.xml",
        r#"<Form><Events><Event name="ПриОткрытии">ПриОткрытии</Event></Events></Form>"#,
    );
    let data = repo.collect();
    assert_eq!(data.forms.len(), 1);
    let row = &data.forms[0];
    assert_eq!(row.owner_full_name, "Documents.Реализация");
    assert_eq!(row.form_name, "ФормаДокумента");
    assert_eq!(
        row.handlers_json.as_deref(),
        Some("[{\"event\":\"ПриОткрытии\",\"handler\":\"ПриОткрытии\"}]")
    );
    assert_eq!(row.parse_errors_json, None);
}

#[test]
fn broken_form_keeps_its_row() {
    let path = "Documents/Invoice/Forms/DocumentForm/Ext/Form.xml";
    for (content, line) in [
        (
            "<Form>\n<Event name=\"OnOpen\">Open</Event>\n<ChildItems>",
            "строка 3",
        ),
        ("<Form>\n<<<<<<< HEAD\n</Form>", "строка 2"),
    ] {
        let mut repo = Repo::new();
        repo.write(path, content);
        let data = repo.collect();
        assert_eq!(data.forms.len(), 1);
        let row = &data.forms[0];
        assert_eq!(row.handlers_json.as_deref(), Some("[]"));
        let errors = row.parse_errors_json.clone().unwrap_or_default();
        assert!(
            errors.starts_with(&format!("[{{\"path\":\"{path}\",\"message\":")),
            "{errors}"
        );
        assert!(errors.contains(line), "{errors}");
    }
}

/// Форма основы, заимствованная расширением: одна строка, у каждой привязки
/// путь её описания; копия основы внутри расширения (`<BaseForm>`) не в счёт.
#[test]
fn shared_form() {
    let mut repo = Repo::new();
    let inner = "Catalogs/Items/Forms/ItemForm/Ext/Form.xml";
    let extension = "extensions/nested/project/Feature";
    repo.write("base/Configuration.xml", "<Configuration/>");
    repo.write(
        &format!("{extension}/Configuration.xml"),
        "<Configuration/>",
    );
    repo.write(
        &format!("base/{inner}"),
        r#"<Form><Event name="OnOpen">BaseOpen</Event></Form>"#,
    );
    repo.write(
        &format!("{extension}/{inner}"),
        r#"<Form><Event name="OnOpen">ExtOpen</Event>
        <BaseForm><Event name="OnOpen">BaseOpen</Event></BaseForm></Form>"#,
    );
    let data = repo.collect();
    assert_eq!(data.forms.len(), 1);
    assert_eq!(
        data.forms[0].handlers_json.clone().unwrap_or_default(),
        format!(
            "[{{\"event\":\"ПриОткрытии\",\"handler\":\"BaseOpen\",\"source_path\":\"base/{inner}\"}},\
             {{\"event\":\"ПриОткрытии\",\"handler\":\"ExtOpen\",\"source_path\":\"{extension}/{inner}\"}}]"
        )
    );
    assert_eq!(
        data.forms[0].source_paths_json,
        format!("[\"base/{inner}\",\"{extension}/{inner}\"]")
    );
}

/// Метаданные формы с именем `Form` лежат в `Forms/Form.xml` и описанием не
/// считаются.
#[test]
fn form_named_form() {
    let mut repo = Repo::new();
    repo.write(
        "DataProcessors/CashForecast/Forms/Form.xml",
        "<MetaDataObject><Form><Properties><Name>Form</Name></Properties></Form></MetaDataObject>",
    );
    repo.write(
        "DataProcessors/CashForecast/Forms/Form/Ext/Form.xml",
        r#"<Form><Events><Event name="OnOpen">OnOpen</Event></Events></Form>"#,
    );
    repo.write("CommonForms/ВыборПериода/Ext/Form.xml", "<Form/>");
    let data = repo.collect();
    let rows: Vec<(&str, &str)> = data
        .forms
        .iter()
        .map(|row| (row.owner_full_name.as_str(), row.form_name.as_str()))
        .collect();
    assert_eq!(
        rows,
        [
            ("CommonForms.ВыборПериода", "ВыборПериода"),
            ("DataProcessors.CashForecast", "Form")
        ]
    );
}

fn template(name: &str, kind: &str) -> String {
    format!(
        "<MetaDataObject xmlns:v8=\"v8\"><Template><Properties><Name>{name}</Name>\
         <Synonym><v8:item><v8:lang>ru</v8:lang><v8:content>Синоним {name}</v8:content></v8:item>\
         </Synonym>{kind}</Properties></Template></MetaDataObject>"
    )
}

/// Паспорта макетов дописываются, если их нет в перечне объектов.
#[test]
fn template_passports() {
    let mut repo = Repo::new();
    repo.write("Configuration.xml", EMPTY_CONFIG);
    let dir = "Catalogs/Оборудование/Templates";
    for (name, kind, file) in [
        (
            "А",
            "<TemplateType>TextDocument</TemplateType>",
            "Template.txt",
        ),
        ("Б", "<TemplateType>AddIn</TemplateType>", "Template.zip"),
        ("В", "", ""),
    ] {
        repo.write(&format!("{dir}/{name}.xml"), &template(name, kind));
        if !file.is_empty() {
            repo.write(&format!("{dir}/{name}/Ext/{file}"), "0123456789");
        }
    }
    let data = repo.collect();
    let names: Vec<&str> = data
        .objects
        .iter()
        .map(|row| row.full_name.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "Catalog.Оборудование.Template.А",
            "Catalog.Оборудование.Template.Б",
            "Catalog.Оборудование.Template.В",
        ]
    );
    assert_eq!(data.objects[0].name, "А");
    assert_eq!(data.objects[0].meta_type, "Template");
    assert_eq!(data.objects[0].synonym.as_deref(), Some("Синоним А"));
    let passport = |at: usize| data.objects[at].attributes_json.clone().unwrap_or_default();
    assert_eq!(
        passport(0),
        format!(
            "{{\"content_file\":\"{dir}/А/Ext/Template.txt\",\"content_indexed\":true,\
             \"content_size_bytes\":10,\"owner\":\"Catalog.Оборудование\",\
             \"template_type\":\"TextDocument\"}}"
        )
    );
    assert!(passport(1).contains("двоичное"), "{}", passport(1));
    assert!(
        passport(2).contains("нет файла содержимого"),
        "{}",
        passport(2)
    );
}

/// Одноимённые макеты: основа важнее, среди внешних — первый по пути.
#[test]
fn duplicate_templates() {
    let mut repo = Repo::new();
    repo.write("base/Configuration.xml", EMPTY_CONFIG);
    for (area, name) in [
        ("External/Обработка 2", "Внешний"),
        ("External/Обработка", "Внешний"),
        ("External/Обработка", "Общий"),
        ("base", "Общий"),
    ] {
        let dir = format!("{area}/DataProcessors/Обмен/Templates");
        repo.write(&format!("{dir}/{name}.xml"), &template(name, ""));
        repo.write(&format!("{dir}/{name}/Ext/Template.xml"), "<Document/>");
    }
    let data = repo.collect();
    assert_eq!(data.objects.len(), 2);
    for (name, area) in [("Внешний", "External/Обработка"), ("Общий", "base")]
    {
        let full_name = format!("DataProcessor.Обмен.Template.{name}");
        let row = data
            .objects
            .iter()
            .find(|row| row.full_name == full_name)
            .unwrap();
        let file = format!("\"{area}/DataProcessors/Обмен/Templates/{name}/Ext/Template.xml\"");
        let passport = row.attributes_json.clone().unwrap_or_default();
        assert!(passport.contains(&file), "{passport}");
    }
}

fn subsystem(name: &str, items: &[&str]) -> String {
    let mut content = String::new();
    for item in items {
        content.push_str(&format!(
            "<xr:Item xsi:type=\"xr:MDObjectRef\">{item}</xr:Item>"
        ));
    }
    format!(
        "<MetaDataObject xmlns:xr=\"x\" xmlns:xsi=\"y\"><Subsystem><Properties><Name>{name}</Name>\
         <Content>{content}</Content></Properties><ChildObjects/></Subsystem></MetaDataObject>"
    )
}

/// Состав заимствованной подсистемы указан идентификаторами из описи.
#[test]
fn subsystem_content_by_identifier() {
    let mut repo = Repo::new();
    let id = "aaaaaaaa-1111-2222-3333-444444444444";
    repo.write("Configuration.xml", EMPTY_CONFIG);
    repo.write(
        "Subsystems/Продажи.xml",
        &subsystem("Продажи", &["Catalog.Контрагенты"]),
    );
    repo.write(
        "Subsystems/Продажи/Subsystems/Розница.xml",
        &subsystem("Розница", &[id, "bbbbbbbb-1111-2222-3333-444444444444"]),
    );
    repo.write(
        "ConfigDumpInfo.xml",
        &format!(
            "<ConfigDumpInfo><Metadata name=\"Catalog.Контрагенты\" id=\"{id}\"/></ConfigDumpInfo>"
        ),
    );
    let data = repo.collect();
    let mut found = links(&data, "subsystem_content");
    found.sort();
    assert_eq!(
        found,
        pairs(&[
            ("Subsystem.Продажи", "Catalog.Контрагенты"),
            ("Subsystem.Продажи.Subsystem.Розница", "Catalog.Контрагенты"),
        ])
    );
}

/// Подсистемы-тёзки у разных родителей остаются раздельными.
#[test]
fn namesake_subsystems() {
    let mut repo = Repo::new();
    repo.write("Configuration.xml", EMPTY_CONFIG);
    for (path, items) in common::NAMESAKES {
        let name = path.rsplit('/').next().unwrap();
        repo.write(&format!("Subsystems/{path}.xml"), &subsystem(name, items));
    }
    let data = repo.collect();
    let mut found = links(&data, "subsystem_content");
    found.sort();
    assert_eq!(found, common::namesake_links());
}

#[test]
fn configuration_level_links_and_rights() {
    let mut repo = Repo::new();
    repo.write("Configuration.xml", EMPTY_CONFIG);
    repo.write(
        "Subsystems/Продажи.xml",
        &subsystem(
            "Продажи",
            &["Document.РеализацияТоваровУслуг", "Catalog.Контрагенты"],
        ),
    );
    repo.write(
        "ExchangePlans/Обмен/Ext/Content.xml",
        r#"<ExchangePlanContent xmlns="z">
  <Item><Metadata>Catalog.Номенклатура</Metadata><AutoRecord>Deny</AutoRecord></Item>
</ExchangePlanContent>"#,
    );
    repo.write(
        "DefinedTypes/Адресат.xml",
        r#"<MetaDataObject xmlns:v8="c"><DefinedType><Properties><Name>Адресат</Name>
  <Type>
<v8:Type>cfg:CatalogRef.Пользователи</v8:Type>
<v8:Type>cfg:EnumRef.ВидыДат</v8:Type>
<v8:Type>xs:string</v8:Type>
  </Type>
</Properties></DefinedType></MetaDataObject>"#,
    );
    repo.write(
        "FunctionalOptions/ФО.xml",
        r#"<MetaDataObject><FunctionalOption><Properties><Name>ФО</Name>
  <Location>InformationRegister.Настройки.Resource.Значение</Location>
  <Content/></Properties></FunctionalOption></MetaDataObject>"#,
    );
    repo.write(
        "Roles/Роль1/Ext/Rights.xml",
        r#"<Rights xmlns="r"><setForNewObjects>true</setForNewObjects><object>
  <name>Document.РеализацияТоваровУслуг</name>
  <right><name>Read</name><value>true</value></right>
  <right><name>Posting</name><value>false</value></right>
</object></Rights>"#,
    );
    let data = repo.collect();
    assert_eq!(links(&data, "subsystem_content").len(), 2);
    assert_eq!(
        links(&data, "exchange_plan_content"),
        pairs(&[("ExchangePlan.Обмен", "Catalog.Номенклатура")])
    );
    assert_eq!(
        links(&data, "defined_type_content"),
        pairs(&[
            ("DefinedType.Адресат", "Catalog.Пользователи"),
            ("DefinedType.Адресат", "Enum.ВидыДат"),
        ])
    );
    for row in &data.data_links {
        assert_eq!(row.is_composite, row.link_kind == "defined_type_content");
        assert_eq!(row.to_object_key, row.to_object.to_lowercase());
    }
    let option = data.data_links.last().unwrap();
    assert_eq!(option.link_kind, "functional_option_location");
    assert_eq!(option.from_object, "FunctionalOption.ФО");
    assert_eq!(
        option.from_path,
        "InformationRegister.Настройки.Resource.Значение"
    );
    assert_eq!(option.to_object, "InformationRegister.Настройки");

    assert_eq!(data.role_rights.len(), 1);
    let right = &data.role_rights[0];
    assert_eq!(
        (right.role_name.as_str(), right.right_name.as_str()),
        ("Роль1", "Read")
    );
    assert_eq!(right.object_name_key, "document.реализациятоваровуслуг");
    // Отказ хранится отдельно.
    assert_eq!(data.role_details.len(), 1);
    assert_eq!(data.role_details[0].right_name, "Posting");
    assert!(!data.role_details[0].granted);
    assert_eq!(data.role_flags.len(), 1);
    assert!(data.role_flags[0].set_for_new_objects);
    assert!(data.parse_issues.is_empty());
}

/// Испорченный файл прав: права до ошибки и запись о неполном разборе.
#[test]
fn incomplete_rights() {
    let mut repo = Repo::new();
    let role = |name: &str| format!("base/Roles/{name}/Ext/Rights.xml");
    let object = |name: &str, end: &str| {
        format!(
            "<object><name>{name}</name><right><name>Read</name><value>true{end}</right></object>\n"
        )
    };
    let first = object("Catalog.Товары", "</value>");
    let second = object("Catalog.Склады", "</valu>");
    repo.write("base/Configuration.xml", EMPTY_CONFIG);
    repo.write(&role("Пустая"), "<Rights></Rights>");
    repo.write(
        &role("Сломанная"),
        &format!("<Rights>{first}{second}</Rights>"),
    );
    repo.write(&role("Оборванная"), &format!("<Rights>{first}<object>"));
    repo.write_bytes(&role("Чужая"), &[0xFF, 0xFE, 0x20]);
    let data = repo.collect();
    let rights: Vec<(&str, &str)> = data
        .role_rights
        .iter()
        .map(|row| (row.role_name.as_str(), row.object_name.as_str()))
        .collect();
    assert_eq!(
        rights,
        [
            ("Оборванная", "Catalog.Товары"),
            ("Сломанная", "Catalog.Товары")
        ]
    );
    let issues: Vec<(&str, &str)> = data
        .parse_issues
        .iter()
        .map(|row| (row.owner.as_str(), row.message.as_str()))
        .collect();
    assert_eq!(issues.len(), 3);
    assert_eq!(
        issues[0],
        (
            "Оборванная",
            "файл прав оборван: не закрыто элементов — 2, права после обрыва не прочитаны"
        )
    );
    assert_eq!(issues[1].0, "Сломанная");
    assert!(
        issues[1].1.starts_with("ошибка разметки на позиции "),
        "{}",
        issues[1].1
    );
    assert!(
        issues[1].1.ends_with("; права после ошибки не прочитаны"),
        "{}",
        issues[1].1
    );
    assert_eq!(issues[2].0, "Чужая");
    assert!(
        issues[2].1.starts_with("файл прав не прочитан: "),
        "{}",
        issues[2].1
    );
    assert!(!issues[2].1.contains(&repo.root), "{}", issues[2].1);
    assert!(data.parse_issues.iter().all(|row| row.layer == "rights"));
    // Нечитаемый файл роли не заводит.
    assert_eq!(data.role_flags.len(), 3);
}

/// Схема компоновки отчёта и связь с объектом из её запроса.
#[test]
fn schema_of_a_report() {
    let mut repo = Repo::new();
    repo.write("Configuration.xml", EMPTY_CONFIG);
    repo.write(
        "Reports/Отчет/Templates/Схема.xml",
        &template(
            "Схема",
            "<TemplateType>DataCompositionSchema</TemplateType>",
        ),
    );
    repo.write(
        "Reports/Отчет/Templates/Схема/Ext/Template.xml",
        common::DCS_WITH_QUERY,
    );
    let data = repo.collect();
    assert_eq!(data.dcs_schemas.len(), 1);
    let row = &data.dcs_schemas[0];
    assert_eq!(row.template_full_name, "Report.Отчет.Template.Схема");
    assert_eq!(row.owner_full_name, "Report.Отчет");
    assert_eq!((row.data_sets_count, row.fields_count), (1, 1));
    // Текст запроса живёт только в таблице наборов.
    assert_eq!(
        row.data_sets_json.as_deref(),
        Some(
            "[{\"name\":\"НаборДанных1\",\"kind\":\"query\",\
             \"fields\":[{\"name\":\"Контрагент\",\"title\":\"Контрагент\"}]}]"
        )
    );
    assert_eq!(
        row.parameters_json.as_deref(),
        Some("[{\"name\":\"НачалоПериода\",\"available_as_field\":true}]")
    );
    assert_eq!(data.dcs_datasets.len(), 1);
    assert_eq!(data.dcs_datasets[0].kind, "query");
    assert_eq!(
        data.dcs_datasets[0].query_text.as_deref(),
        Some("ВЫБРАТЬ Контрагент ИЗ Справочник.Контрагенты")
    );
    assert_eq!(
        links(&data, "dcs_query"),
        pairs(&[("Report.Отчет", "Catalog.Контрагенты")])
    );
    assert_eq!(data.data_links[0].from_path, "Схема.НаборДанных1");
    assert_eq!(data.data_links[0].to_object_key, "catalog.контрагенты");
}

/// У общего макета паспорта нет: файл узнаётся по корневому тегу.
#[test]
fn schema_of_a_common_template() {
    let mut repo = Repo::new();
    repo.write("Configuration.xml", EMPTY_CONFIG);
    repo.write(
        "CommonTemplates/Схема/Ext/Template.xml",
        common::DCS_WITH_QUERY,
    );
    repo.write("CommonTemplates/Печать/Ext/Template.xml", "<document/>");
    repo.object("CommonTemplate", "Печать");
    repo.object("CommonTemplate", "Схема");
    let data = repo.collect();
    assert_eq!(data.dcs_schemas.len(), 1);
    assert_eq!(data.dcs_schemas[0].owner_full_name, "CommonTemplate.Схема");
    assert_eq!(
        links(&data, "dcs_query"),
        pairs(&[("CommonTemplate.Схема", "Catalog.Контрагенты")])
    );
}

/// Папка с выгрузкой внутри папки другой выгрузки — не область: макетов в ней не ищут.
#[test]
fn common_template_of_a_nested_dump() {
    for (inner, is_found) in [
        ("Roles/Чужое", false),
        ("CommonForms/Ф/Ext", false),
        ("Другое", true),
    ] {
        let mut repo = Repo::new();
        repo.write("base/Configuration.xml", EMPTY_CONFIG);
        repo.write(&format!("base/{inner}/Configuration.xml"), EMPTY_CONFIG);
        let path = format!("base/{inner}/CommonTemplates/С/Ext/Template.xml");
        repo.write(&path, common::DCS_WITH_QUERY);
        repo.object("CommonTemplate", "С");
        let found = repo.collect().dcs_schemas.len();
        assert_eq!(found, usize::from(is_found), "{inner}");
    }
}

/// Части объединения идут сразу за ним и ссылаются на его строку, наборы
/// вложенной схемы — после корневых, с путём схемы.
#[test]
fn datasets_of_unions_and_nested_schemas() {
    let mut repo = Repo::new();
    repo.write("Configuration.xml", EMPTY_CONFIG);
    repo.write(
        "CommonTemplates/С/Ext/Template.xml",
        r#"<DataCompositionSchema xmlns:xsi="x">
  <dataSet xsi:type="DataSetUnion"><name>О</name>
    <item><name>Ч1</name><query>ВЫБРАТЬ 1 ИЗ Документ.А</query></item>
    <item><name>Ч2</name><query>ВЫБРАТЬ 1 ИЗ Документ.Б</query></item>
  </dataSet>
  <nestedSchema><name>В</name><schema>
    <dataSet><name>Н</name><query>ВЫБРАТЬ 1 ИЗ Документ.В</query></dataSet>
  </schema></nestedSchema>
  <dataSet><name>К</name></dataSet>
</DataCompositionSchema>"#,
    );
    repo.object("CommonTemplate", "С");
    let data = repo.collect();
    let rows: Vec<(&str, &str, Option<usize>, &str)> = data
        .dcs_datasets
        .iter()
        .map(|row| {
            let (name, parent) = (row.data_set_name.as_str(), row.parent_set.as_str());
            (name, parent, row.parent, row.nested_schema.as_str())
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("О", "", None, ""),
            ("Ч1", "О", Some(0), ""),
            ("Ч2", "О", Some(0), ""),
            ("К", "", None, ""),
            ("Н", "", None, "В"),
        ]
    );
    assert_eq!(data.dcs_schemas[0].data_sets_count, 4);
    let paths: Vec<&str> = data
        .data_links
        .iter()
        .map(|row| row.from_path.as_str())
        .collect();
    assert_eq!(paths, ["С.В.Н", "С.Ч1", "С.Ч2"]);
}
