//! Поисковые слова процедур: тесты `terms.rs` оригинала.

use ci_bsl_graph::terms::*;

#[test]
fn split_camel_cyrillic() {
    assert_eq!(
        split_identifier("УточнитьДанныеПоШтрихкоду"),
        vec!["уточнить", "данные", "по", "штрихкоду"]
    );
}

#[test]
fn yo_folds_to_e_everywhere() {
    // Идентификаторы: «РасчётСебестоимости» нормализуется без ё.
    assert_eq!(
        split_identifier("РасчётСебестоимости"),
        vec!["расчет", "себестоимости"]
    );
    // Свободный текст (синонимы, комментарии): та же свёртка.
    assert_eq!(fold_text("Учёт партий"), "учет партий");
}

#[test]
fn split_latin_and_underscores() {
    assert_eq!(split_identifier("RefineBarcode"), vec!["refine", "barcode"]);
    assert_eq!(
        split_identifier("ent_ДоработкаОбмена"),
        vec!["ent", "доработка", "обмена"]
    );
}

#[test]
fn split_acronym_and_digits() {
    assert_eq!(split_identifier("XMLReader"), vec!["xml", "reader"]);
    assert_eq!(
        split_identifier("ПолучитьHTTPОтвет"),
        vec!["получить", "http", "ответ"]
    );
    assert_eq!(
        split_identifier("Форма2Элемент"),
        vec!["форма", "2", "элемент"]
    );
}

#[test]
fn object_from_paths() {
    assert_eq!(
        object_from_module_path("Catalogs/Номенклатура/Ext/ObjectModule.bsl"),
        Some(("Catalog", "Номенклатура".to_string()))
    );
    // Форма того же объекта → тот же владелец.
    assert_eq!(
        object_from_module_path("Documents/Реализация/Forms/ФормаДокумента/Ext/Form/Module.bsl"),
        Some(("Document", "Реализация".to_string()))
    );
    // Sub-config-префикс (base/, extensions/<имя>/) не мешает.
    assert_eq!(
        object_from_module_path("base/CommonModules/РаботаСоСкидками/Ext/Module.bsl"),
        Some(("CommonModule", "РаботаСоСкидками".to_string()))
    );
    assert_eq!(
        object_from_module_path("Configuration/ManagedApplicationModule.bsl"),
        None
    );
}

#[test]
fn comment_extraction() {
    let lines = vec![
        "////////////////////////////////",
        "// Уточняет данные по штрихкоду.",
        "// Параметры: Штрихкод - Строка.",
        "&НаСервере",
        "Процедура УточнитьДанные()",
    ];
    // Процедура на строке 5 (1-based).
    assert_eq!(
        extract_leading_comment(&lines, 5),
        Some("Уточняет данные по штрихкоду. Параметры: Штрихкод - Строка.".to_string())
    );
    // Нет комментария над строкой 1.
    assert_eq!(extract_leading_comment(&lines, 1), None);
}

#[test]
fn comment_stops_at_code() {
    let lines = vec!["КонецПроцедуры", "", "Процедура Другая()"];
    // Пустая строка над процедурой → комментария нет.
    assert_eq!(extract_leading_comment(&lines, 3), None);
}

#[test]
fn build_terms_full_and_dedup() {
    let t = build_terms(
        "УточнитьШтрихкод",
        Some("Номенклатура"),
        Some("Номенклатура"),
        Some("Уточняет штрихкод товара"),
    );
    // Синоним «Номенклатура» дублирует слова объекта → схлопнут.
    assert_eq!(
        t,
        "уточнить штрихкод, номенклатура, уточняет штрихкод товара"
    );

    let t2 = build_terms("RefineBarcode", None, None, None);
    assert_eq!(t2, "refine barcode");
}

#[test]
fn leading_comment_after_byte_order_mark() {
    let lines = [
        "\u{feff}// Отправляет уведомление.",
        "// Есть вложения.",
        "Процедура А()",
    ];
    assert_eq!(
        ci_bsl_graph::terms::extract_leading_comment(&lines, 3).as_deref(),
        Some("Отправляет уведомление. Есть вложения.")
    );
}
