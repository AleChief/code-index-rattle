//! Общие функции путей. Ожидания — из `index_extras/tests.rs` и `scan.rs` оригинала.

mod support;

use ci_bsl_base::nfc::nfc;
use ci_bsl_meta::common::{
    compare_areas, decode_form_path, extension_name, object_full_name_any,
    object_full_name_from_path, sub_config_roots, subsystem_full_name, template_owner_from_path,
};
use ci_bsl_meta::edt::detect_srcs;
use ci_bsl_meta::modules::form_dir;
use ci_bsl_meta::scan::RepoScan;
use support::Fixture;

fn pair(owner: &str, form: &str) -> Option<(String, String)> {
    Some((owner.to_string(), form.to_string()))
}

#[test]
fn full_names_from_paths() {
    let known = object_full_name_from_path("base/Catalogs/Товары.xml");
    assert_eq!(known, Some(("Catalog", "Catalog.Товары".to_string())));
    for path in [
        "Roles/Админ.xml",
        "Catalogs/Товары.txt",
        "Прочее/Товары.xml",
        "x.xml",
    ] {
        assert_eq!(object_full_name_from_path(path), None, "{path}");
    }
    let any = object_full_name_any("Roles/Админ.xml");
    assert_eq!(any, Some(("Role", "Role.Админ".to_string())));
    // Имя файла в разложенной форме.
    let decomposed = object_full_name_from_path("Documents/Тестовыи\u{306}.xml");
    assert_eq!(
        decomposed,
        Some(("Document", "Document.Тестовый".to_string()))
    );
    assert_eq!(nfc("Тестовыи\u{306}"), "Тестовый");
    assert_eq!(
        template_owner_from_path("base/Catalogs/Контрагенты/Templates/X.xml").as_deref(),
        Some("Catalog.Контрагенты")
    );
    assert_eq!(template_owner_from_path("Templates/X.xml"), None);
}

#[test]
fn subsystem_names_follow_parents() {
    for (path, expected) in [
        ("A.xml", Some("Subsystem.A")),
        ("A/Subsystems/B.xml", Some("Subsystem.A.Subsystem.B")),
        (
            "A/Subsystems/B/Subsystems/C.xml",
            Some("Subsystem.A.Subsystem.B.Subsystem.C"),
        ),
        ("A/A.mdo", Some("Subsystem.A")),
        ("A/Subsystems/B/B.mdo", Some("Subsystem.A.Subsystem.B")),
        ("A/Ext/CommandInterface.xml", None),
        ("A/Forms/B.xml", None),
        ("A/Subsystems/B/C.mdo", None),
        ("A/Subsystems", None),
    ] {
        let full = format!("r/Subsystems/{path}");
        let name = subsystem_full_name("r/Subsystems", full.as_str());
        assert_eq!(name.as_deref(), expected, "{path}");
    }
    assert_eq!(subsystem_full_name("r/Subsystems", "r/Прочее/A.xml"), None);
}

#[test]
fn areas_are_ordered_base_first() {
    let expected = [
        "",
        "base",
        "ERP/Reports/cf",
        "External/Обработка",
        "cfe/Б",
        "extensions/А",
        "extensions/Б",
    ];
    let mut areas: Vec<&str> = expected.to_vec();
    areas.reverse();
    areas.sort_by(|a: &&str, b: &&str| compare_areas(a, b));
    assert_eq!(areas, expected);
    assert_eq!(extension_name(""), "");
    assert_eq!(extension_name("base"), "");
    assert_eq!(extension_name("extensions/EF_A"), "extensions/EF_A");
}

#[test]
fn dump_content_is_not_searched_for_areas() {
    let fixture = Fixture::new("areas");
    for path in [
        "Configuration.xml",
        "Catalogs/Х/Configuration.xml",
        "Documents/Х/Configuration.xml",
        "Ext/Configuration.xml",
        // Проект EDT рядом с выгрузкой.
        "edt/src/Configuration/Configuration.mdo",
        "edt/src/Reports/Х/Configuration.xml",
        "ERP/Reports/cf/Configuration.xml",
    ] {
        fixture.write(path, "<Configuration/>");
    }
    assert_eq!(sub_config_roots(&fixture.repo()), ["", "ERP/Reports/cf"]);
    // Репозиторий, открытый на самой папке объектов, обходится.
    let inner = ci_bsl_meta::files::Repo::open(format!("{}/Catalogs", fixture.root).as_str());
    assert_eq!(sub_config_roots(&inner), ["Х"]);
}

#[test]
fn equivalent_name_is_found() {
    let fixture = Fixture::new("equivalent");
    fixture.write("K.xml", "<x/>");
    fixture.write("Тестовыи\u{306}/a.xml", "<y/>");
    let repo = fixture.repo();
    // Знак кельвина в NFC — обычная K.
    assert_eq!(repo.equivalent("\u{212a}.xml").as_deref(), Some("K.xml"));
    assert_eq!(
        repo.equivalent("Тестовый").as_deref(),
        Some("Тестовыи\u{306}")
    );
    // Сверяется только последнее имя, папки должны быть записаны точно.
    assert_eq!(repo.equivalent("Тестовый/a.xml"), None);
    assert_eq!(repo.equivalent("нет.xml"), None);
}

#[test]
fn form_paths_in_both_layouts() {
    let fixture = Fixture::new("form-paths");
    fixture.write("Configuration.xml", "<Configuration/>");
    let repo = fixture.repo();
    for (path, expected) in [
        (
            "CommonForms/ВыборПериода/Ext/Form.xml",
            pair("CommonForms.ВыборПериода", "ВыборПериода"),
        ),
        (
            "Documents/Реализация/Forms/ФормаДокумента/Ext/Form.xml",
            pair("Documents.Реализация", "ФормаДокумента"),
        ),
        (
            "Catalogs/Forms/Forms/Forms/Ext/Form.xml",
            pair("Catalogs.Forms", "Forms"),
        ),
        // Форма по имени `Ext` без вложенной папки `Ext`.
        (
            "Catalogs/CommonForms/Forms/Ext/Form.xml",
            pair("Catalogs.CommonForms", "Ext"),
        ),
        (
            "CommonForms/CommonForms/Ext/Form.xml",
            pair("CommonForms.CommonForms", "CommonForms"),
        ),
        ("Catalogs/Товары/Ext/Form.xml", None),
    ] {
        assert_eq!(decode_form_path(&repo, path), expected, "{path}");
    }
}

#[test]
fn modules_named_like_form_folders() {
    for (path, expected) in [
        ("CommonModules/Forms/Ext/Module.bsl", None),
        ("HTTPServices/CommonForms/Ext/Module.bsl", None),
        ("Bots/Forms/Ext/Module.bsl", None),
        ("IntegrationServices/CommonForms/Ext/Module.bsl", None),
        ("proj/src/cf/CommonModules/Forms/Ext/Module.bsl", None),
        ("proj/src/cf/WebServices/Forms/Ext/Module.bsl", None),
        ("CommonModules/Общий/Ext/Module.bsl", None),
        ("Catalogs/Ext/Ext/ObjectModule.bsl", None),
        (
            "CommonForms/Forms/Ext/Form/Module.bsl",
            Some(("CommonForms/Forms", false)),
        ),
        (
            "Catalogs/A/Forms/Form/Ext/Form/Module.bsl",
            Some(("Catalogs/A/Forms/Form", false)),
        ),
        (
            "src/Catalogs/A/Forms/B/Module.bsl",
            Some(("src/Catalogs/A/Forms/B", true)),
        ),
    ] {
        assert_eq!(form_dir(path), expected, "{path}");
    }
}

#[test]
fn edt_marker_parent_and_depth() {
    let fixture = Fixture::new("edt-marker");
    for path in [
        "proj/src/Other/Configuration.mdo",
        "proj/wrong/configuration/Configuration.mdo",
        "proj/too/deep/Configuration/Configuration.mdo",
    ] {
        fixture.write(path, "");
    }
    let none: Vec<String> = Vec::new();
    assert_eq!(detect_srcs(&fixture.repo()), none);
    fixture.write("proj/src/Configuration/Configuration.mdo", "");
    assert_eq!(detect_srcs(&fixture.repo()), ["proj/src"]);
    fixture.write("proj/Configuration/Configuration.mdo", "");
    assert_eq!(detect_srcs(&fixture.repo()), ["proj", "proj/src"]);
}

#[test]
fn files_are_sorted_by_purpose() {
    let fixture = Fixture::new("scan");
    for path in [
        "base/Configuration.xml",
        "base/ConfigDumpInfo.xml",
        "base/Catalogs/Товары.xml",
        "base/Catalogs/Товары/Forms/Форма/Ext/Form.xml",
        "base/Catalogs/Товары/Forms/Форма.xml",
        "base/Catalogs/Товары/Templates/Печать.xml",
        "base/Catalogs/Товары/Templates/Печать/Ext/Template.dcs",
        "base/Catalogs/Товары/Ext/Predefined.xml",
        "base/Subsystems/Продажи/Subsystems/Опт.xml",
        "base/EventSubscriptions/Подписка.xml",
        "base/Roles/Админ/Ext/Rights.xml",
        "base/DefinedTypes/Тип.xml",
        "base/FunctionalOptions/Опция.xml",
        "base/ExchangePlans/Обмен/Ext/Content.xml",
        "base/CommonModules/Общий/Ext/Module.bsl",
        "base/CommonModules/Заглавный/Ext/Module.BSL",
        "extensions/EF_A/Configuration.xml",
    ] {
        fixture.write(path, "<x/>");
    }
    let scan = RepoScan::build(&fixture.repo());
    assert_eq!(scan.sub_roots, ["base", "extensions/EF_A"]);
    assert_eq!(
        scan.root_xmls,
        [
            "base/Catalogs/Товары.xml",
            "base/DefinedTypes/Тип.xml",
            "base/EventSubscriptions/Подписка.xml",
            "base/FunctionalOptions/Опция.xml",
        ]
    );
    assert_eq!(
        scan.nested_subsystems,
        ["base/Subsystems/Продажи/Subsystems/Опт.xml"]
    );
    assert_eq!(
        scan.form_xmls,
        ["base/Catalogs/Товары/Forms/Форма/Ext/Form.xml"]
    );
    assert_eq!(
        scan.form_descriptors,
        ["base/Catalogs/Товары/Forms/Форма.xml"]
    );
    assert_eq!(
        scan.template_descriptors,
        ["base/Catalogs/Товары/Templates/Печать.xml"]
    );
    assert_eq!(scan.event_sub_xmls.len(), 1);
    assert_eq!(scan.rights_files.len(), 1);
    assert_eq!(scan.defined_types.len(), 1);
    assert_eq!(scan.functional_options.len(), 1);
    assert_eq!(scan.exchange_content.len(), 1);
    // Регистр расширения не важен.
    assert_eq!(scan.bsl_files.len(), 2);
    assert_eq!(
        scan.sub_root_of("base/Catalogs/Товары/Ext/Predefined.xml"),
        Some("base")
    );
    assert_eq!(scan.sub_root_of("README.md"), None);
}
