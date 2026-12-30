//! Таблицы по маленьким выгрузкам. Ожидания — из `index_extras/tests.rs` оригинала.

mod support;

use support::{Fixture, configuration, module_lines, object, object_lines, passport};

const ADOPTED: &str = "<ObjectBelonging>Adopted</ObjectBelonging>";

fn synonym(text: &str) -> String {
    format!(
        "<Synonym><v8:item><v8:lang>ru</v8:lang><v8:content>{text}</v8:content></v8:item></Synonym>"
    )
}

fn attribute(name: &str, type_name: &str) -> String {
    format!(
        "<Attribute><Properties><Name>{name}</Name><Type><v8:Type>{type_name}</v8:Type></Type>\
         </Properties></Attribute>"
    )
}

#[test]
fn decomposed_file_names_join_configuration() {
    let fixture = Fixture::new("nfd");
    let name = "Тестовыи\u{306}Документ";
    fixture.write(
        "Configuration.xml",
        configuration(&[("Document", "ТестовыйДокумент")]).as_str(),
    );
    fixture.write(
        format!("Documents/{name}.xml").as_str(),
        format!(
            "<MetaDataObject><Document uuid=\"test-uuid\"><Properties><Name>ТестовыйДокумент</Name>\
             <RegisterRecords><xr:Item>AccumulationRegister.ТестовыйРегистр</xr:Item></RegisterRecords>\
             </Properties><ChildObjects>{}</ChildObjects></Document></MetaDataObject>",
            attribute("Реквизит", "xs:string")
        )
        .as_str(),
    );
    fixture.write(
        format!("Documents/{name}/Ext/ObjectModule.bsl").as_str(),
        "",
    );
    let data = fixture.collect(&[]);
    assert_eq!(object_lines(&data), ["Document.ТестовыйДокумент []"]);
    assert_eq!(
        data.objects[0].attributes_json.as_deref(),
        Some(
            r#"{"attributes":[{"name":"Реквизит","type":"Строка"}],"dimensions":[],"resources":[],"tabular_sections":[]}"#
        )
    );
    assert_eq!(data.modules.len(), 1);
    assert_eq!(data.modules[0].object_name, "Documents.ТестовыйДокумент");
    assert_eq!(data.data_links.len(), 1);
    let link = &data.data_links[0];
    assert_eq!(link.from_object, "Document.ТестовыйДокумент");
    assert_eq!(link.to_object, "AccumulationRegister.ТестовыйРегистр");
    assert_eq!(link.to_object_key, "accumulationregister.тестовыйрегистр");
    assert_eq!(link.link_kind, "recorder");
}

#[test]
fn owners_of_extension_objects() {
    let fixture = Fixture::new("owners");
    let purpose = "<Configuration><Properties><ConfigurationExtensionPurpose>Customization\
                   </ConfigurationExtensionPurpose></Properties>";
    for (area, names) in [
        ("base", vec!["Общий", "БезТега"]),
        ("cf_vendor", vec!["Поставщик"]),
        ("extensions/Р", vec!["Общий", "БезТега", "Свой", "Тёзка"]),
        ("extensions/Я", vec!["Тёзка"]),
        // Расширение вне `extensions` и `cfe` узнаётся по `Configuration.xml`.
        ("Доработка", vec!["Отдельный"]),
    ] {
        let mut objects: Vec<(&str, &str)> = Vec::new();
        for name in names {
            objects.push(("Catalog", name));
            let adopted = area == "extensions/Р" && name == "Общий";
            let belonging = if adopted { ADOPTED } else { "" };
            fixture.write(
                format!("{area}/Catalogs/{name}.xml").as_str(),
                object("Catalog", "u", name, belonging).as_str(),
            );
        }
        // Верхние подсистемы, как и остальные объекты, перечисляет `Configuration.xml`.
        if area == "base" {
            objects.push(("Subsystem", "Раздел"));
        }
        let mut text = configuration(&objects);
        if area == "Доработка" {
            text = text.replace("<Configuration>", purpose);
        }
        fixture.write(format!("{area}/Configuration.xml").as_str(), text.as_str());
    }
    let nested = "Subsystems/Раздел/Subsystems";
    for (path, belonging, name) in [
        ("base/Subsystems/Раздел.xml".to_string(), "", "Раздел"),
        (format!("base/{nested}/Общая.xml"), "", "Общая"),
        (
            "extensions/Р/Subsystems/Раздел.xml".to_string(),
            ADOPTED,
            "Раздел",
        ),
        (format!("extensions/Р/{nested}/Общая.xml"), "", "Общая"),
        (format!("extensions/Р/{nested}/Своя.xml"), "", "Своя"),
    ] {
        fixture.write(
            path.as_str(),
            object("Subsystem", "u", name, belonging).as_str(),
        );
    }
    assert_eq!(
        object_lines(&fixture.collect(&[])),
        [
            "Catalog.БезТега []",
            "Catalog.Общий []",
            "Catalog.Отдельный [Доработка]",
            "Catalog.Поставщик []",
            "Catalog.Свой [extensions/Р]",
            "Catalog.Тёзка [extensions/Р]",
            "Subsystem.Раздел []",
            "Subsystem.Раздел.Subsystem.Общая []",
            "Subsystem.Раздел.Subsystem.Своя [extensions/Р]",
        ]
    );
}

#[test]
fn excluded_folder_is_not_indexed() {
    let fixture = Fixture::new("excluded");
    for (area, name) in [("cf", "ОбъектА"), ("cf_vendor", "ВендорОбъект")] {
        fixture.write(
            format!("{area}/Configuration.xml").as_str(),
            configuration(&[("Catalog", name)]).as_str(),
        );
        fixture.write(
            format!("{area}/Catalogs/{name}.xml").as_str(),
            object("Catalog", "u", name, "").as_str(),
        );
        fixture.write(
            format!("{area}/Catalogs/{name}/Ext/ManagerModule.bsl").as_str(),
            "",
        );
    }
    let data = fixture.collect(&[]);
    assert_eq!(data.objects.len(), 2);
    assert_eq!(data.modules.len(), 2);
    fixture.write(
        ".code-index/config.json",
        r#"{"exclude_dirs":["cf_vendor"]}"#,
    );
    let data = fixture.collect(&[]);
    assert_eq!(object_lines(&data), ["Catalog.ОбъектА []"]);
    assert_eq!(
        module_lines(&data),
        ["Catalogs.ОбъектА.ManagerModule u cf/Catalogs/ОбъектА/Ext/ManagerModule.bsl"]
    );
    assert_eq!(data.modules[0].extension_name.as_deref(), Some("cf"));
    // Одно негодное поле отменяет настройки целиком.
    for config in [
        r#"{"exclude_dirs":["cf_vendor"],"max_files":"много"}"#,
        r#"{"exclude_dirs":["cf_vendor", 1]}"#,
        r#"{"exclude_dirs":["cf_vendor"]"#,
    ] {
        fixture.write(".code-index/config.json", config);
        assert_eq!(fixture.collect(&[]).objects.len(), 2, "{config}");
    }
}

#[test]
fn nested_subsystems_have_synonyms() {
    let fixture = Fixture::new("subsystems");
    fixture.write(
        "Configuration.xml",
        configuration(&[("Subsystem", "Продажи")]).as_str(),
    );
    for (path, name, text) in [
        ("Subsystems/Продажи.xml", "Продажи", "Продажи и оплаты"),
        (
            "Subsystems/Продажи/Subsystems/Розница.xml",
            "Розница",
            "Розничные продажи",
        ),
    ] {
        fixture.write(
            path,
            object("Subsystem", "u", name, synonym(text).as_str()).as_str(),
        );
    }
    let data = fixture.collect(&[]);
    assert_eq!(data.objects.len(), 2);
    assert_eq!(data.objects[0].full_name, "Subsystem.Продажи");
    assert_eq!(data.objects[0].synonym.as_deref(), Some("Продажи и оплаты"));
    let nested = &data.objects[1];
    assert_eq!(nested.full_name, "Subsystem.Продажи.Subsystem.Розница");
    assert_eq!(nested.name, "Розница");
    assert_eq!(nested.synonym.as_deref(), Some("Розничные продажи"));
    assert_eq!(
        nested.synonyms_json.as_deref(),
        Some(r#"{"ru":"Розничные продажи"}"#)
    );
}

#[test]
fn command_modules_take_command_uuid() {
    let fixture = Fixture::new("commands");
    fixture.write("Configuration.xml", configuration(&[]).as_str());
    // Имя команды может совпасть с именем объекта.
    fixture.write(
        "Reports/АнализПродаж.xml",
        "<MetaDataObject><Report uuid=\"report\"><Properties><Name>АнализПродаж</Name></Properties>\
         <ChildObjects><Command uuid=\"same\"><Properties><Name>АнализПродаж</Name></Properties></Command>\
         <Command uuid=\"other\"><Properties><Name>ПоКлиентам</Name></Properties></Command>\
         </ChildObjects></Report></MetaDataObject>",
    );
    for name in ["АнализПродаж", "ПоКлиентам", "Неизвестная"] {
        fixture.write(
            format!("Reports/АнализПродаж/Commands/{name}/Ext/CommandModule.bsl").as_str(),
            "",
        );
    }
    // Общая команда — сама объект.
    fixture.write(
        "CommonCommands/Commands.xml",
        object("CommonCommand", "common", "Commands", "").as_str(),
    );
    fixture.write("CommonCommands/Commands/Ext/CommandModule.bsl", "");
    assert_eq!(
        module_lines(&fixture.collect(&[])),
        [
            "CommonCommands.Commands.CommandModule common CommonCommands/Commands/Ext/CommandModule.bsl",
            "Reports.АнализПродаж.Command.АнализПродаж.CommandModule same \
             Reports/АнализПродаж/Commands/АнализПродаж/Ext/CommandModule.bsl",
            "Reports.АнализПродаж.Command.ПоКлиентам.CommandModule other \
             Reports/АнализПродаж/Commands/ПоКлиентам/Ext/CommandModule.bsl",
        ]
    );
}

#[test]
fn modules_with_reserved_names() {
    let fixture = Fixture::new("reserved");
    fixture.write("Configuration.xml", configuration(&[]).as_str());
    for (kind, xml, module) in [
        (
            "CommonModule",
            "CommonModules/Forms.xml",
            "CommonModules/Forms/Ext/Module.bsl",
        ),
        ("Bot", "Bots/Forms.xml", "Bots/Forms/Ext/Module.bsl"),
        (
            "Catalog",
            "Catalogs/Ext.xml",
            "Catalogs/Ext/Ext/ObjectModule.bsl",
        ),
        (
            "CommonForm",
            "CommonForms/Forms.xml",
            "CommonForms/Forms/Ext/Form/Module.bsl",
        ),
        (
            "Form",
            "DataProcessors/Cash/Forms/Form.xml",
            "DataProcessors/Cash/Forms/Form/Ext/Form/Module.bsl",
        ),
    ] {
        fixture.write(xml, object(kind, kind, "X", "").as_str());
        fixture.write(module, "");
    }
    // Форма без своего описания берёт UUID из `Form.xml`, а без него пропускается.
    fixture.write("Catalogs/A/Forms/B/Ext/Form.xml", "<Form uuid=\"inner\"/>");
    fixture.write("Catalogs/A/Forms/B/Ext/Form/Module.bsl", "");
    fixture.write("Catalogs/A/Forms/C/Ext/Form/Module.bsl", "");
    assert_eq!(
        module_lines(&fixture.collect(&[])),
        [
            "Bots.Forms.Module Bot Bots/Forms/Ext/Module.bsl",
            "Catalogs.A.Form.B.FormModule inner Catalogs/A/Forms/B/Ext/Form/Module.bsl",
            "Catalogs.Ext.ObjectModule Catalog Catalogs/Ext/Ext/ObjectModule.bsl",
            "CommonForms.Forms.FormModule CommonForm CommonForms/Forms/Ext/Form/Module.bsl",
            "CommonModules.Forms.Module CommonModule CommonModules/Forms/Ext/Module.bsl",
            "DataProcessors.Cash.Form.Form.FormModule Form \
             DataProcessors/Cash/Forms/Form/Ext/Form/Module.bsl",
        ]
    );
}

#[test]
fn manifest_of_all_areas() {
    let fixture = Fixture::new("manifest");
    fixture.write("base/Configuration.xml", "<MetaDataObject/>");
    fixture.write(
        "base/ConfigDumpInfo.xml",
        r#"<ConfigDumpInfo><ConfigVersions>
          <Metadata name="Catalog.Контрагенты" id="c-uuid" configVersion="cbase">
            <Metadata name="Catalog.Контрагенты.Attribute.ИНН" id="a-uuid"/>
          </Metadata>
          <Metadata name="Document.ЗаказКлиента" id="d-uuid" configVersion="zbase"/>
        </ConfigVersions></ConfigDumpInfo>"#,
    );
    fixture.write(
        "base/Catalogs/Контрагенты.xml",
        object("Catalog", "c-uuid", "Контрагенты", "").as_str(),
    );
    fixture.write("base/Catalogs/Контрагенты/Ext/ObjectModule.bsl", "");
    fixture.write("extensions/EF_A/Configuration.xml", "<MetaDataObject/>");
    fixture.write(
        "extensions/EF_A/ConfigDumpInfo.xml",
        r#"<ConfigDumpInfo><ConfigVersions>
          <Metadata name="Catalog.МойОбъект" id="m-uuid" configVersion="mynative"/>
          <Metadata name="Catalog.Контрагенты" id="c-uuid" configVersion="cext"/>
        </ConfigVersions></ConfigDumpInfo>"#,
    );
    let data = fixture.collect(&[]);
    let mut lines: Vec<String> = Vec::new();
    for row in &data.manifest {
        lines.push(format!(
            "[{}] {} {}",
            row.area, row.full_name, row.config_version
        ));
    }
    assert_eq!(
        lines,
        [
            "[] Catalog.Контрагенты cbase",
            "[] Catalog.Контрагенты.Attribute.ИНН ",
            "[] Document.ЗаказКлиента zbase",
            "[extensions/EF_A] Catalog.Контрагенты cext",
            "[extensions/EF_A] Catalog.МойОбъект mynative",
        ]
    );
    assert_eq!(data.modules[0].config_version.as_deref(), Some("cbase"));
}

#[test]
fn templates_have_passports() {
    let fixture = Fixture::new("templates");
    fixture.write(
        "Configuration.xml",
        configuration(&[("Catalog", "Контрагенты")]).as_str(),
    );
    let dir = "Catalogs/Контрагенты/Templates";
    for (name, kind, content) in [
        ("Карточка", "SpreadsheetDocument", "Template.xml"),
        ("Данные", "TextDocument", "Template.txt"),
        ("Драйвер", "AddIn", "Template.zip"),
        ("Большой", "SpreadsheetDocument", "Template.mxlx"),
        ("Пустой", "", ""),
    ] {
        let mut properties = synonym(format!("Подпись {name}").as_str());
        if !kind.is_empty() {
            properties.push_str(format!("<TemplateType>{kind}</TemplateType>").as_str());
        }
        fixture.write(
            format!("{dir}/{name}.xml").as_str(),
            object("Template", "u", name, properties.as_str()).as_str(),
        );
        if !content.is_empty() {
            fixture.write(format!("{dir}/{name}/Ext/{content}").as_str(), "12345");
        }
    }
    let data = fixture.collect(&["Catalogs/Контрагенты/Templates/Карточка/Ext/Template.xml"]);
    let of = |name: &str| -> String {
        passport(
            &data,
            format!("Catalog.Контрагенты.Template.{name}").as_str(),
        )
    };
    assert_eq!(
        of("Карточка"),
        concat!(
            r#"{"content_file":"Catalogs/Контрагенты/Templates/Карточка/Ext/Template.xml","#,
            r#""content_indexed":true,"content_size_bytes":5,"owner":"Catalog.Контрагенты","#,
            r#""template_type":"SpreadsheetDocument"}"#
        )
    );
    for (name, reason) in [
        ("Данные", "превышает предел размера"),
        ("Драйвер", "двоичное"),
        ("Большой", "табличный документ"),
        ("Пустой", "нет файла содержимого"),
    ] {
        let text = of(name);
        assert!(text.contains(r#""content_indexed":false"#), "{text}");
        assert!(text.contains(reason), "{text}");
    }
    assert_eq!(data.objects.len(), 6);
    assert_eq!(data.objects[1].synonym.as_deref(), Some("Подпись Большой"));
}

#[test]
fn first_of_equal_templates_wins() {
    let fixture = Fixture::new("equal-templates");
    fixture.write("base/Configuration.xml", configuration(&[]).as_str());
    for (area, name) in [
        ("External/Обработка", "Внешний"),
        ("External/Обработка 2", "Внешний"),
        ("External/Обработка", "Общий"),
        ("base", "Общий"),
    ] {
        let dir = format!("{area}/DataProcessors/Обмен/Templates/{name}");
        fixture.write(
            format!("{dir}.xml").as_str(),
            object("Template", "u", name, "").as_str(),
        );
        fixture.write(format!("{dir}/Ext/Template.xml").as_str(), "<Document/>");
    }
    let data = fixture.collect(&[]);
    for (name, area) in [("Внешний", "External/Обработка"), ("Общий", "base")]
    {
        let text = passport(
            &data,
            format!("DataProcessor.Обмен.Template.{name}").as_str(),
        );
        let file = format!(
            "\"content_file\":\"{area}/DataProcessors/Обмен/Templates/{name}/Ext/Template.xml\""
        );
        assert!(text.contains(file.as_str()), "{text}");
    }
    assert_eq!(data.objects.len(), 2);
}

#[test]
fn links_and_attributes_are_merged_over_areas() {
    let fixture = Fixture::new("links");
    for (area, name, target) in [
        ("base", "Контрагент", "Контрагенты"),
        ("extensions/Р", "УОП_Склад", "Склады"),
    ] {
        fixture.write(
            format!("{area}/Configuration.xml").as_str(),
            configuration(&[("Document", "Заказ")]).as_str(),
        );
        fixture.write(
            format!("{area}/Documents/Заказ.xml").as_str(),
            format!(
                "<MetaDataObject><Document uuid=\"d\"><Properties><Name>Заказ</Name></Properties>\
                 <ChildObjects>{}{}</ChildObjects></Document></MetaDataObject>",
                attribute(name, format!("cfg:CatalogRef.{target}").as_str()),
                attribute("Общее", format!("cfg:CatalogRef.{target}").as_str()),
            )
            .as_str(),
        );
    }
    let data = fixture.collect(&[]);
    let mut lines: Vec<String> = Vec::new();
    for link in &data.data_links {
        lines.push(format!(
            "{}.{} > {}",
            link.from_object, link.from_path, link.to_object
        ));
    }
    assert_eq!(
        lines,
        [
            "Document.Заказ.Контрагент > Catalog.Контрагенты",
            "Document.Заказ.Общее > Catalog.Контрагенты",
            "Document.Заказ.УОП_Склад > Catalog.Склады",
            // Тип общего реквизита — от основы, а связь есть и от расширения.
            "Document.Заказ.Общее > Catalog.Склады",
        ]
    );
    assert_eq!(
        data.objects[0].attributes_json.as_deref(),
        Some(concat!(
            r#"{"attributes":[{"name":"Контрагент","type":"СправочникСсылка.Контрагенты"},"#,
            r#"{"name":"Общее","type":"СправочникСсылка.Контрагенты"},"#,
            r#"{"name":"УОП_Склад","type":"СправочникСсылка.Склады"}],"#,
            r#""dimensions":[],"resources":[],"tabular_sections":[]}"#
        ))
    );
}

#[test]
fn broken_files_are_reported() {
    let fixture = Fixture::new("issues");
    fixture.write(
        "Configuration.xml",
        configuration(&[("Catalog", "Обрыв"), ("Catalog", "Чужой")]).as_str(),
    );
    fixture.write(
        "Catalogs/Обрыв.xml",
        "<MetaDataObject><Catalog uuid=\"u\"><Properties><Name>Обрыв</Name>",
    );
    fixture.write_bytes("Catalogs/Чужой.xml", &[0x3C, 0xD2, 0xEE, 0x3E]);
    // Состава у роли нет, но синоним потерян: оригинал о таком файле молчит.
    fixture.write_bytes("Roles/Чужая.xml", &[0x3C, 0xD2, 0xEE, 0x3E]);
    let data = fixture.collect(&[]);
    assert_eq!(data.parse_issues.len(), 3);
    let cut = &data.parse_issues[0];
    assert_eq!(cut.path, "Catalogs/Обрыв.xml");
    assert_eq!(cut.layer, "object");
    assert_eq!(cut.owner, "Catalog.Обрыв");
    assert!(cut.message.starts_with("файл объекта оборван"));
    let foreign = &data.parse_issues[1];
    assert_eq!(foreign.owner, "Catalog.Чужой");
    assert!(foreign.message.starts_with("файл объекта не прочитан: "));
    assert_eq!(data.parse_issues[2].path, "Roles/Чужая.xml");
    assert_eq!(data.parse_issues[2].owner, "Role.Чужая");
}

fn mdo(kind: &str, uuid: &str, name: &str, body: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <mdclass:{kind} xmlns:mdclass=\"http://g5.1c.ru/v8/dt/metadata/mdclass\" uuid=\"{uuid}\">\
         <name>{name}</name>{body}</mdclass:{kind}>"
    )
}

fn edt(name: &str) -> Fixture {
    let fixture = Fixture::new(name);
    fixture.write(
        "src/Configuration/Configuration.mdo",
        mdo("Configuration", "cfg", "Конфигурация", "").as_str(),
    );
    fixture
}

#[test]
fn edt_subsystems_and_templates() {
    let fixture = edt("edt-objects");
    for (path, kind, name) in [
        ("Subsystems/Продажи/Продажи.mdo", "Subsystem", "Продажи"),
        (
            "Subsystems/Продажи/Subsystems/Розница/Розница.mdo",
            "Subsystem",
            "Розница",
        ),
        (
            "Subsystems/Продажи/Subsystems/Розница/Subsystems/Касса/Касса.mdo",
            "Subsystem",
            "Касса",
        ),
        ("Catalogs/Товары/Товары.mdo", "Catalog", "Товары"),
    ] {
        let body = format!("<synonym><key>ru</key><value>Синоним {name}</value></synonym>");
        fixture.write(
            format!("src/{path}").as_str(),
            mdo(kind, "u", name, body.as_str()).as_str(),
        );
    }
    fixture.write(
        "src/Reports/Отчет/Отчет.mdo",
        mdo(
            "Report",
            "u",
            "Отчет",
            "<templates><name>Схема</name><templateType>DataCompositionSchema</templateType></templates>\
             <templates><name>Печать</name></templates>",
        )
        .as_str(),
    );
    fixture.write("src/Reports/Отчет/Templates/Схема/Template.dcs", "<x/>");
    fixture.write("src/Reports/Отчет/Templates/Печать/Template.mxlx", "PK");
    let data = fixture.collect(&["src/Reports/Отчет/Templates/Схема/Template.dcs"]);
    assert_eq!(
        object_lines(&data),
        [
            "Catalog.Товары []",
            "Report.Отчет []",
            "Report.Отчет.Template.Печать []",
            "Report.Отчет.Template.Схема []",
            "Subsystem.Продажи []",
            "Subsystem.Продажи.Subsystem.Розница []",
            "Subsystem.Продажи.Subsystem.Розница.Subsystem.Касса []",
        ]
    );
    for row in &data.objects {
        if row.meta_type == "Subsystem" {
            let expected = format!("Синоним {}", row.name);
            assert_eq!(row.synonym, Some(expected));
        }
    }
    let schema = passport(&data, "Report.Отчет.Template.Схема");
    assert!(schema.contains(r#""content_indexed":true"#), "{schema}");
    let print = passport(&data, "Report.Отчет.Template.Печать");
    assert!(
        print.contains(r#""template_type":"SpreadsheetDocument""#),
        "{print}"
    );
    assert!(print.contains("табличный документ"), "{print}");
}

#[test]
fn edt_modules_take_uuids_from_owner() {
    let fixture = edt("edt-modules");
    fixture.write(
        "src/Catalogs/Forms/Forms.mdo",
        mdo(
            "Catalog",
            "object",
            "Forms",
            "<forms uuid=\"nested\"><name>Forms</name></forms>\
             <commands uuid=\"com&amp;mand\"><name>Commands</name></commands>",
        )
        .as_str(),
    );
    fixture.write(
        "src/CommonForms/Forms/Forms.mdo",
        mdo("CommonForm", "common", "Forms", "").as_str(),
    );
    for path in [
        "src/Catalogs/Forms/ManagerModule.bsl",
        "src/Catalogs/Forms/Forms/Forms/Module.bsl",
        "src/Catalogs/Forms/Commands/Commands/CommandModule.bsl",
        "src/CommonForms/Forms/Module.bsl",
        // Модуль самой конфигурации в перечень не входит.
        "src/Configuration/SessionModule.bsl",
    ] {
        fixture.write(path, "");
    }
    let data = fixture.collect(&[]);
    assert_eq!(
        module_lines(&data),
        [
            // Сущность в UUID из `.mdo` оригинал не раскрывает.
            "Catalogs.Forms.Command.Commands.CommandModule com&amp;mand \
             src/Catalogs/Forms/Commands/Commands/CommandModule.bsl",
            "Catalogs.Forms.Form.Forms.FormModule nested src/Catalogs/Forms/Forms/Forms/Module.bsl",
            "Catalogs.Forms.ManagerModule object src/Catalogs/Forms/ManagerModule.bsl",
            "CommonForms.Forms.FormModule common src/CommonForms/Forms/Module.bsl",
        ]
    );
    for row in &data.modules {
        assert_eq!(row.config_version, None);
        assert_eq!(row.extension_name.as_deref(), Some(""));
    }
}

#[test]
fn second_edt_project_is_an_extension() {
    let fixture = edt("edt-extension");
    fixture.write(
        "exts/ext/src/Configuration/Configuration.mdo",
        mdo("Configuration", "x", "Ext", "<namePrefix>Р_</namePrefix>").as_str(),
    );
    for (src, reference) in [("src", "Основа"), ("exts/ext/src", "Расширение")] {
        let body = format!(
            "<attributes><name>Поле</name><type><types>CatalogRef.{reference}</types></type></attributes>"
        );
        fixture.write(
            format!("{src}/Catalogs/Товары/Товары.mdo").as_str(),
            mdo("Catalog", "u", "Товары", body.as_str()).as_str(),
        );
        fixture.write(
            format!("{src}/Catalogs/Товары/ObjectModule.bsl").as_str(),
            "",
        );
    }
    let data = fixture.collect(&[]);
    assert_eq!(data.objects.len(), 1);
    let json = data.objects[0].attributes_json.clone().unwrap_or_default();
    assert!(json.contains("СправочникСсылка.Основа"), "{json}");
    assert_eq!(data.data_links.len(), 2);
    let mut areas: Vec<String> = Vec::new();
    for row in &data.modules {
        areas.push(row.extension_name.clone().unwrap_or_default());
    }
    assert_eq!(areas, ["", "exts/ext/src"]);
}

#[test]
fn folder_without_configuration_gives_only_templates() {
    let fixture = Fixture::new("no-areas");
    fixture.write(
        "Catalogs/Товары.xml",
        object("Catalog", "u", "Товары", "").as_str(),
    );
    fixture.write("Catalogs/Товары/Ext/ObjectModule.bsl", "");
    fixture.write(
        "Catalogs/Товары/Templates/М.xml",
        object("Template", "u", "М", "").as_str(),
    );
    let data = fixture.collect(&[]);
    assert_eq!(object_lines(&data), ["Catalog.Товары.Template.М []"]);
    assert!(data.modules.is_empty());
    assert!(data.data_links.is_empty());
}
