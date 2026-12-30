//! Обращения к объектам в модулях, запросах и XML: тесты `code_usages.rs` оригинала.

use ci_bsl_graph::code_usages::{self, Usage, make_usage};
use ci_bsl_graph::meta_forms::{
    MetaMaps, normalize_object_ref, normalize_sql_object_refs, owner_ref_from_path,
};
use ci_bsl_graph::meta_tables::META_FORMS;
use ci_bsl_graph::preprocessor::{Condition, condition as preprocessor_condition};
use ci_bsl_graph::xml_usages::extract_xml_usages;
use std::collections::HashSet;

/// Окончания типов, которые бывают не у всех видов.
const EN_REF_SUFFIXES_BY_RU: &[(&str, &str)] = &[
    ("МенеджерЗаписи", "RecordManager"),
    ("МенеджерЗначения", "ValueManager"),
    ("ТабличнаяЧасть", "TabularSection"),
    ("ТабличнаяЧастьСтрока", "TabularSectionRow"),
];

fn extract_code_usages(content: &str) -> Vec<Usage> {
    code_usages::extract_code_usages(&MetaMaps::new(), content)
}

fn extract_extra_usages(content: &str, owner: Option<&str>) -> Vec<Usage> {
    code_usages::extract_extra_usages(&MetaMaps::new(), content, owner)
}

fn extract_code_usages_for_index(content: &str, owner: Option<&str>) -> Vec<Usage> {
    code_usages::extract_for_index(&MetaMaps::new(), content, owner)
}

fn extract_query_usages(text: &str) -> Vec<Usage> {
    ci_bsl_graph::query_usages::extract_query_usages(&MetaMaps::new(), text)
}

fn kinds(c: &str) -> Vec<(String, Option<String>, &'static str)> {
    extract_code_usages(c)
        .into_iter()
        .map(|u| (u.object_ref, u.member_path, u.usage_kind))
        .collect()
}

/// То же для дополнительных каналов ([`extract_extra_usages`]): они живут
/// отдельно от базового разбора, потому что пересекаются с ним по входу
/// (макеты/картинки разобраны дважды — см. `extract_code_usages_for_index`).
fn extra_kinds(c: &str) -> Vec<(String, Option<String>, &'static str)> {
    extract_extra_usages(c, None)
        .into_iter()
        .map(|u| (u.object_ref, u.member_path, u.usage_kind))
        .collect()
}

/// То же для текста запроса вне строковых литералов (`extract_query_usages`).
fn qkinds(c: &str) -> Vec<(String, Option<String>, &'static str)> {
    extract_query_usages(c)
        .into_iter()
        .map(|u| (u.object_ref, u.member_path, u.usage_kind))
        .collect()
}

#[test]
fn manager_in_code() {
    let r = kinds("Док = Документы.ПриобретениеТоваровУслуг.СоздатьДокумент();");
    assert_eq!(
        r,
        vec![(
            "Document.ПриобретениеТоваровУслуг".to_string(),
            None,
            "manager"
        )]
    );
}

#[test]
fn manager_ignored_in_string_and_comment() {
    // В строке и в комментарии Документы.X не должен ловиться как manager.
    assert!(
        kinds("Сообщить(\"Документы.Заказ внутри строки\");")
            .iter()
            .all(|(_, _, k)| *k != "manager")
    );
    assert!(kinds("// Документы.Заказ в комментарии").is_empty());
}

#[test]
fn manager_after_metadata_prefix() {
    // `Метаданные.Справочники.X` — коллекция вторым сегментом (E-11).
    let r = kinds("Если ПравоДоступа(\"Чтение\", Метаданные.Справочники.Организации) Тогда");
    assert!(
        r.contains(&("Catalog.Организации".to_string(), None, "manager")),
        "обращение через объект Метаданные обязано попадать в индекс, получено: {r:?}"
    );
}

/// #167: имя объекта литералом в скобках — та же строка, что через точку.
#[test]
fn manager_by_name_in_brackets() {
    for (code, expected) in [
        (
            "М = Документы[\"Накладная\"].ПустаяСсылка();",
            "Document.Накладная",
        ),
        ("М = Документы[\"Накладная\"];", "Document.Накладная"),
        (
            "М = регистрысведений [ \"Цены\" ];",
            "InformationRegister.Цены",
        ),
        ("M = Catalogs[\"Goods\"].EmptyRef();", "Catalog.Goods"),
        ("M = CATALOGS[\t\"Goods\" ];", "Catalog.Goods"),
        (
            "М = Метаданные.Документы[\"Накладная\"];",
            "Document.Накладная",
        ),
        // Литерал берётся свой, а не первый в строке.
        (
            "Сообщить(\"Текст\"); М = Документы[\"Накладная\"];",
            "Document.Накладная",
        ),
    ] {
        let found = extract_code_usages_for_index(code, None);
        let (kind, name) = expected.split_once('.').unwrap();
        let usage = make_usage(kind, name, None, "manager", 1);
        assert_eq!(found, [usage], "{code}");
    }
}

#[test]
fn manager_in_brackets_ignored_without_single_name_literal() {
    for code in [
        // Переменная и выражение.
        "М = Документы[Имя];",
        "M = Catalogs[Name];",
        "М = Документы[\"Накладная\" + Суффикс];",
        "М = Документы[Префикс + \"Накладная\"];",
        // Поле другого объекта и чужая коллекция.
        "М = Форма.Документы[\"Накладная\"];",
        "M = Form.Catalogs[\"Goods\"];",
        "М = Форма.Метаданные.Документы[\"Накладная\"];",
        "М = МоиДокументы[\"Накладная\"];",
        // Комментарий и текст внутри литерала.
        "// М = Документы[\"Накладная\"];",
        "С = \"Документы[\"\"Накладная\"\"]\";",
        // Литерал не похож на имя.
        "М = Документы[\"\"];",
        "М = Документы[\"Два слова\"];",
        "М = Документы[\"1\"];",
    ] {
        let found = extract_code_usages_for_index(code, None);
        assert!(found.is_empty(), "{code}: {found:?}");
    }
}

#[test]
fn manager_document_journal_and_filter_criterion() {
    // Категории, которых раньше не было в таблице форм (E-10).
    let r = kinds("Ж = ЖурналыДокументов.ЖурналОпераций.СоставДокументов(\"X\");");
    assert_eq!(
        r,
        vec![(
            "DocumentJournal.ЖурналОпераций".to_string(),
            None,
            "manager"
        )]
    );
    let r = kinds("Т = КритерииОтбора.СвязанныеДокументы.Состав;");
    assert_eq!(
        r,
        vec![(
            "FilterCriterion.СвязанныеДокументы".to_string(),
            None,
            "manager"
        )]
    );
    let r = kinds("П = Последовательности.ПартииТоваров.СоздатьНаборЗаписей();");
    assert_eq!(
        r,
        vec![("Sequence.ПартииТоваров".to_string(), None, "manager")]
    );
}

#[test]
fn ref_type_ru_in_string() {
    let r = kinds("Т = Тип(\"СправочникСсылка.Контрагенты\");");
    assert_eq!(
        r,
        vec![("Catalog.Контрагенты".to_string(), None, "ref_type")]
    );
}

/// Русские типы по синтакс-помощнику: `…Список`, `…Выборка`, объект и менеджер
/// отчёта и обработки, менеджер константы — как их английские пары.
#[test]
fn ref_type_ru_full_set_from_syntax_helper() {
    for (src, expected) in [
        (
            "Т = Тип(\"ОбработкаОбъект.Загрузка\");",
            "DataProcessor.Загрузка",
        ),
        ("Т = Тип(\"ОтчетМенеджер.Продажи\");", "Report.Продажи"),
        (
            "Т = Тип(\"КонстантаМенеджер.ВалютаУчета\");",
            "Constant.ВалютаУчета",
        ),
        (
            "Т = Тип(\"СправочникВыборка.Контрагенты\");",
            "Catalog.Контрагенты",
        ),
        (
            "Т = Тип(\"РегистрСведенийСписок.Цены\");",
            "InformationRegister.Цены",
        ),
    ] {
        assert_eq!(
            kinds(src),
            vec![(expected.to_string(), None, "ref_type")],
            "{src}"
        );
    }
}

/// Менеджер записи регистра сведений, менеджер значения константы и типы
/// табличных частей — в русском и английском вариантах. У типа табличной части
/// объект — второй сегмент, имя табличной части в ссылку не идёт.
#[test]
fn ref_type_record_manager_value_manager_and_tabular_sections() {
    for (src, expected) in [
        (
            "Т = Тип(\"РегистрСведенийМенеджерЗаписи.Цены\");",
            "InformationRegister.Цены",
        ),
        (
            "T = Type(\"InformationRegisterRecordManager.Prices\");",
            "InformationRegister.Prices",
        ),
        (
            "Т = Тип(\"КонстантаМенеджерЗначения.ВалютаУчета\");",
            "Constant.ВалютаУчета",
        ),
        (
            "T = Type(\"ConstantValueManager.Currency\");",
            "Constant.Currency",
        ),
        (
            "Т = Тип(\"ДокументТабличнаяЧастьСтрока.Заказ.Товары\");",
            "Document.Заказ",
        ),
        (
            "Т = Тип(\"СправочникТабличнаяЧасть.Товары.Штрихкоды\");",
            "Catalog.Товары",
        ),
        (
            "Т = Тип(\"ОбработкаТабличнаяЧастьСтрока.Загрузка.Строки\");",
            "DataProcessor.Загрузка",
        ),
        (
            "T = Type(\"CatalogTabularSectionRow.Products.Barcodes\");",
            "Catalog.Products",
        ),
        (
            "T = Type(\"DocumentTabularSection.Order.Goods\");",
            "Document.Order",
        ),
        (
            "Шаблон = \"ОбработкаТабличнаяЧастьСтрока.Загрузка.%1\";",
            "DataProcessor.Загрузка",
        ),
    ] {
        assert_eq!(
            kinds(src),
            vec![(expected.to_string(), None, "ref_type")],
            "{src}"
        );
    }
    // Псевдоним таблицы в тексте запроса, названный как тип табличной
    // части, и его поле через точку — не обращение к объекту
    // `Ссылка`/`Ref`/`Value`.
    for src in [
        "Т = \"ВЫБРАТЬ\n|\tДокументТабличнаяЧасть.Ссылка КАК Ссылка\";",
        "Q = \"SELECT\n|\tCatalogTabularSection.Ref AS Item,\n|\tCatalogTabularSectionRow.Value\";",
        "Q = \"CASE WHEN VALUETYPE(CatalogTabularSection.Value) = &T THEN CatalogTabularSection.Value.Owner END\";",
        "Т = \"ВЫБРАТЬ ДокументТабличнаяЧасть.Ссылка, документтабличнаячасть.Ссылка.Владелец\";",
    ] {
        assert!(
            kinds(src).iter().all(|(_, _, kind)| *kind != "ref_type"),
            "{src}: {:?}",
            kinds(src)
        );
    }
}

#[test]
fn constructor_argument_survives_long_preprocessor_conditions() {
    let alias = "Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";";
    let target = "\"CatalogTabularSection.Products.Barcodes\"";
    for count in [8, 9, 32] {
        for operator in [" Or ", " And "] {
            let condition = (0..count)
                .map(|symbol| format!("Flag{symbol}"))
                .collect::<Vec<_>>()
                .join(operator);
            let src = format!(
                "{alias}\nX = Type(\n#If {condition} Then\n{target}\n#Else\n\"Number\"\n#EndIf\n);"
            );
            let refs: Vec<_> = kinds(&src)
                .into_iter()
                .filter(|(_, _, kind)| *kind == "ref_type")
                .collect();
            assert_eq!(
                refs,
                [("Catalog.Products".to_string(), None, "ref_type")],
                "{condition}"
            );
        }
    }
}

#[test]
fn type_constructor_receiver_is_checked_after_preprocessing() {
    let alias = "Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";";
    let target = "\"CatalogTabularSection.Products.Barcodes\"";
    for (prefix, has_type) in [
        ("Factory.\n#If Server Then\n#EndIf", false),
        ("#If Server Then\nFactory.\n#EndIf", false),
        ("Factory.\n#Delete\nUnused\n#EndDelete", false),
        ("#Delete\nFactory.\n#EndDelete", true),
        (
            "#If Server Then\n#If Not Server Then\nFactory.\n#EndIf\n#EndIf",
            true,
        ),
        (
            "Factory.\n#If Server Then\nType(\"Number\");\n#EndIf",
            false,
        ),
    ] {
        let src = format!("{alias}\nX =\n{prefix}\nType({target});");
        let refs: Vec<_> = kinds(&src)
            .into_iter()
            .filter(|(_, _, kind)| *kind == "ref_type")
            .collect();
        assert_eq!(refs.len(), usize::from(has_type), "{src}: {refs:?}");
    }
}

/// Псевдоним, объявленный через `AS` / `КАК`, и его поле через точку — не тип
/// табличной части, в том числе когда объявление в другой строке запроса.
#[test]
fn tabular_section_alias_declared_with_as_is_not_a_type() {
    for src in [
        "Q = \"SELECT CatalogTabularSection.Owner.Description FROM Catalog.Products AS CatalogTabularSection\";",
        "Q = \"SELECT\n|\tCatalogTabularSection.Owner.Description\n|FROM\n|\tCatalog.Products AS CatalogTabularSection\";",
        "Т = \"ВЫБРАТЬ\n|\tДокументТабличнаяЧасть.Ссылка.Дата\n|ИЗ\n|\tДокумент.Заказ.Товары КАК ДокументТабличнаяЧасть\";",
    ] {
        assert!(
            kinds(src).iter().all(|(_, _, kind)| *kind != "ref_type"),
            "{src}: {:?}",
            kinds(src)
        );
    }
    assert_eq!(
        kinds("T = Type(\"CatalogTabularSection.Products.Barcodes\");"),
        vec![("Catalog.Products".to_string(), None, "ref_type")]
    );
    assert!(
        kinds(
            "Q = \"SELECT CatalogTabularSection.Owner.Description \"\n\
                   + \"FROM Catalog.Products AS CatalogTabularSection\";"
        )
        .iter()
        .all(|(_, _, kind)| *kind != "ref_type"),
        "псевдоним объявлен в другой части сцепления того же запроса"
    );
    // Запрос, собранный несколькими присваиваниями: поле псевдонима до его
    // объявления и после.
    for src in [
        "Q = \"SELECT CatalogTabularSection.Owner.Description \";\n\
             Q = Q + \"FROM Catalog.Products AS CatalogTabularSection\";",
        "Текст = \"ВЫБРАТЬ 1 ИЗ Документ.Заказ.Товары КАК ДокументТабличнаяЧасть\";\n\
             Текст = Текст + \" ГДЕ ДокументТабличнаяЧасть.Ссылка.Дата > &Дата\";",
        // Литерал из одних имён - тоже часть текста запроса, а не тип.
        "Q = \"SELECT \";\n\
             Q = Q + \"CatalogTabularSection.Owner.Description\";\n\
             Q = Q + \" FROM Catalog.Products AS CatalogTabularSection\";",
        "Q = \"SELECT \" + \"CatalogTabularSection.Owner.Description, CatalogTabularSection.Owner.Code\" \
             + \" FROM Catalog.Products AS CatalogTabularSection\";",
        "Q = StrTemplate(\"SELECT %1 FROM Catalog.Products AS CatalogTabularSection\", \
             \"CatalogTabularSection.Owner.Description\");",
        "F = New DataCompositionField(\"CatalogTabularSection.Owner.Description\");\n\
             Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";",
        // Псевдоним в литерале без точки.
        "Q = \"SELECT CatalogTabularSection.Owner.Description FROM \" + Table + \" AS CatalogTabularSection\";",
        // Метод объекта и литерал, продолженный сцеплением, - не имя типа.
        "Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n\
             X = Factory.Type(\"CatalogTabularSection.Owner.Description\");",
        "Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n\
             X = Type(\"CatalogTabularSection.Owner.Description\" + Suffix);",
        // Метод объекта при любом форматировании.
        "Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n\
             X = Factory . Type(\"CatalogTabularSection.Owner.Description\");",
        "Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n\
             X = Factory.\n\
             Type(\"CatalogTabularSection.Owner.Description\");",
        "Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n\
             X = Factory\n\
             .Type(\"CatalogTabularSection.Owner.Description\");",
        "Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n\
             X = Factory. // method\n\
             Type(\"CatalogTabularSection.Owner.Description\");",
        // Ветка препроцессора со сцеплением - не имя типа.
        "Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n\
             X = Type(\n\
             #If Server Then\n\
             \"Number\"\n\
             #Else\n\
             \"CatalogTabularSection.Owner.Description\" + Suffix\n\
             #EndIf\n\
             );",
        // Многострочный литерал - не имя типа.
        "Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n\
             X = Type(\"CatalogTabularSection.Owner.Description\n\
             |Text\");",
        // Четвёртый аргумент `TypeDescription` - квалификаторы, не типы.
        "Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n\
             X = New TypeDescription(Base, , , \"CatalogTabularSection.Owner.Description\");",
        // Сцепление после `#EndIf` и в `#Insert` приписано к литералу.
        "Suffix = \"\";\n\
             Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n\
             X = Type(\n\
             #If Server Then\n\
             \"CatalogTabularSection.Owner.Description\"\n\
             #Else\n\
             \"Number\"\n\
             #EndIf\n\
             + Suffix\n\
             );",
        "Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n\
             X = Type(\"CatalogTabularSection.Owner.Description\"\n\
             #Insert\n\
             + Suffix\n\
             #EndInsert\n\
             );",
        "Suffix = \"\";\n\
             Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n\
             X = Type(\n\
             #If Server Then\n\
             \"CatalogTabularSection.Owner.Description\"\n\
             #Else\n\
             \"Number\"\n\
             #EndIf\n\
             #Insert\n\
             + Suffix\n\
             #EndInsert\n\
             );",
        // Сцепление в ветке приписано и к литералу вне веток.
        "Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n\
             X = Type(\"CatalogTabularSection.Owner.Description\"\n\
             #If Server Then\n\
             + Suffix\n\
             #EndIf\n\
             );",
        // Запятая вложенного вызова не делит аргументы конструктора.
        "Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n\
             X = New TypeDescription(F(A, \"CatalogTabularSection.Owner.Description\"));",
        // Вложенный `#If` внутри аргумента не разбирается.
        "Suffix = \"\";\n\
             Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n\
             X = Type(\n\
             #If Server Then\n\
             #If Server Then\n\
             \"CatalogTabularSection.Owner.Description\"\n\
             #Else\n\
             \"Number\"\n\
             #EndIf\n\
             + Suffix\n\
             #Else\n\
             \"String\"\n\
             #EndIf\n\
             );",
        // Литерал во вложенном вызове - не аргумент конструктора.
        "Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n\
             X = Type(Name(\n\
             #If Server Then\n\
             \"CatalogTabularSection.Owner.Description\"\n\
             #EndIf\n\
             ));",
        // Сцепление на следующей строке.
        "Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n\
             X = Type(\"CatalogTabularSection.Owner.Description\"\n\
             + Suffix);",
    ] {
        assert!(
            kinds(src).iter().all(|(_, _, kind)| *kind != "ref_type"),
            "{src}: {:?}",
            kinds(src)
        );
    }
    // Тот же запрос: тело на строке заголовка метода, перенос после точки,
    // препроцессор и маркеры правки внутри сцепления.
    for src in [
        "Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\"\n\
             #Delete\n\
             + \" WHERE 1 = 1\";\n\
             #EndDelete\n\
             #Insert\n\
             + \" WHERE CatalogTabularSection.Owner.Description = 1\";\n\
             #EndInsert",
        "Q = \"SELECT CatalogTabularSection.Owner.Description \" + Async + \
             \" FROM Catalog.Products AS CatalogTabularSection\";",
        "X = 1;\n\
             #If Server Then\n\
             Q = \"SELECT 1 \"\n\
             #Delete\n\
             #Else\n\
             Q = \"SELECT CatalogTabularSection.Owner.Description \"\n\
             #EndDelete\n\
             #EndIf\n\
             \t+ \"FROM Catalog.Products AS CatalogTabularSection\";",
        "Q = \"SELECT CatalogTabularSection.Owner.Description \"\n\
             #If Server Then\n\
             \t+ \"FROM Catalog.Products AS X\";\n\
             Q = \"SELECT 1 \"\n\
             #EndIf\n\
             \t+ \"FROM Catalog.Products AS CatalogTabularSection\";",
        "Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\"\n\
             #If Server Then\n\
             \t+ \" WHERE 1 = 1\";\n\
             #Else\n\
             \t+ \" WHERE CatalogTabularSection.Owner.Description = &Name\";\n\
             #EndIf",
        "#If Server Then\n\
             X = 1;\n\
             Q = \"SELECT 1 \"\n\
             #Else\n\
             Q = \"SELECT CatalogTabularSection.Owner.Description \"\n\
             #EndIf\n\
             \t+ \"FROM Catalog.Products AS CatalogTabularSection\";",
        "Procedure P() Q = \"SELECT CatalogTabularSection.Owner.Description \"\n\
             \t+ \"FROM Catalog.Products AS CatalogTabularSection\";\n\
             EndProcedure",
        "Q = \"SELECT CatalogTabularSection.Owner.Description \" + Parts.\n\
             \tIf + \"FROM Catalog.Products AS CatalogTabularSection\";",
        "Q = \"SELECT CatalogTabularSection.Owner.Description \"\n\
             #If Server Then\n\
             \t+ \"FROM Catalog.Products AS CatalogTabularSection\"\n\
             #EndIf\n\
             \t;",
        "Т = \"ВЫБРАТЬ ДокументТабличнаяЧасть.Ссылка.Дата \"\n\
             #Вставка\n\
             \t+ \"ИЗ Документ.Заказ.Товары КАК ДокументТабличнаяЧасть\"\n\
             #КонецВставки\n\
             \t;",
    ] {
        assert!(
            kinds(src).iter().all(|(_, _, kind)| *kind != "ref_type"),
            "{src}: {:?}",
            kinds(src)
        );
    }
}

/// Аргумент разбирается в каждом варианте условий `#Если`, при котором
/// действует сам вызов: сцепление в другом блоке, который может действовать
/// вместе с литералом, приписано к нему так же, как сцепление в его
/// собственной ветке, а блоки со взаимоисключающими условиями — те же ветки
/// одного блока. Вариант, в котором блок вокруг вызова его исключает, не
/// считается. Одиночный литерал в ветке остаётся именем типа.
#[test]
fn concatenation_in_another_preprocessor_block_is_not_a_type() {
    let head = "Procedure P()\n\
                    Suffix = \"NamePart\";\n\
                    Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n";
    for body in [
        "X = Type(\n\
             #If Server Then\n\
             \"CatalogTabularSection.Owner.Description\"\n\
             #Else\n\
             \"Number\"\n\
             #EndIf\n\
             #If Server Then\n\
             + Suffix\n\
             #EndIf\n\
             );",
        "X = Type(\n\
             #If Server Then\n\
             \"CatalogTabularSection.Owner.Description\"\n\
             + Suffix\n\
             #Else\n\
             \"Number\"\n\
             #EndIf\n\
             );",
        // Граница аргумента в ветке: без `Server` первый аргумент —
        // литерал со сцеплением.
        "X = New TypeDescription(\n\
             \"CatalogTabularSection.Owner.Description\"\n\
             #If Server Then\n\
             , \"Number\"\n\
             #EndIf\n\
             + Suffix\n\
             );",
        "X = Type(\"CatalogTabularSection.Owner.Description\"\n\
             #If Server Then\n\
             );\n\
             #Else\n\
             + Suffix);\n\
             #EndIf",
        // Вложенный `#If` в ветке литерала, сцепление после него.
        "X = Type(\n\
             #If Server Then\n\
             \"CatalogTabularSection.Owner.Description\"\n\
             #If Client Then\n\
             #EndIf\n\
             + Suffix\n\
             #Else\n\
             \"Number\"\n\
             #EndIf\n\
             );",
        // Строки препроцессора между `Type` и скобкой не сдвигают условия
        // блоков внутри вызова.
        "X = Type\n\
             #If Not Server Then\n\
             #Else\n\
             #EndIf\n\
             (\n\
             #If Server Then\n\
             \"CatalogTabularSection.Owner.Description\"\n\
             #Else\n\
             \"Number\"\n\
             #EndIf\n\
             #If Server Then\n\
             + Suffix\n\
             #EndIf\n\
             );",
        // Независимые символы: оба блока могут действовать вместе.
        "X = Type(\n\
             #If Server Then\n\
             \"CatalogTabularSection.Owner.Description\"\n\
             #EndIf\n\
             #If Not Client Then\n\
             + Suffix\n\
             #EndIf\n\
             );",
        // Условие, которое не разобрано, — отдельный символ.
        "X = Type(\n\
             #If Server Then\n\
             \"CatalogTabularSection.Owner.Description\"\n\
             #EndIf\n\
             #If Not (Server Then\n\
             + Suffix\n\
             #EndIf\n\
             );",
        // В другом варианте тот же литерал — четвёртый аргумент
        // (квалификаторы), а не тип.
        "X = New TypeDescription(\n\
             #If Server Then\n\
             Source, Added, Removed,\n\
             #EndIf\n\
             \"CatalogTabularSection.Owner.Description\"\n\
             );",
        // Имя конструктора только в одной ветке, скобка общая.
        "#If Server Then\n\
             X = Type\n\
             #Else\n\
             X = Format\n\
             #EndIf\n\
             (\"CatalogTabularSection.Owner.Description\");",
        // Скобки в ветках, литерал общий: в другом варианте он аргумент
        // другого вызова.
        "#If Server Then\n\
             X = Type(\n\
             #Else\n\
             X = Format(\n\
             #EndIf\n\
             \"CatalogTabularSection.Owner.Description\");",
        // Имя только в ветке: без `Server` остаются скобки-группировка.
        "X =\n\
             #If Server Then\n\
             Type\n\
             #EndIf\n\
             (\"CatalogTabularSection.Owner.Description\");",
        // Пустая первая ветка, скобка сразу в `#Else`: с `Server` литерал
        // сцеплен во втором блоке.
        "X = Type(\"CatalogTabularSection.Owner.Description\"\n\
             #If Server Then\n\
             #Else\n\
             )\n\
             #EndIf\n\
             #If Server Then\n\
             + Suffix)\n\
             #EndIf\n\
             ;",
        // Вызов не закрыт до конца инструкции.
        "X = New TypeDescription(\"CatalogTabularSection.Owner.Description\",;",
        // Без блока вокруг вызова сцепление достижимо.
        "X = Type(\"CatalogTabularSection.Owner.Description\"\n\
             #If Not Server Then\n\
             + Suffix\n\
             #EndIf\n\
             );",
        // Литерал в другом блоке тоже стоит рядом с литералом.
        "X = Type(\n\
             #If Server Then\n\
             \"CatalogTabularSection.Owner.Description\"\n\
             #EndIf\n\
             #If Client Then\n\
             \"Number\"\n\
             #EndIf\n\
             );",
    ] {
        let src = format!("{head}{body}\nEndProcedure");
        assert!(
            kinds(&src).iter().all(|(_, _, kind)| *kind != "ref_type"),
            "{src}: {:?}",
            kinds(&src)
        );
    }
    for body in [
        "X = Type(\n\
             #If Server Then\n\
             \"CatalogTabularSection.Owner.Description\"\n\
             #Else\n\
             \"Number\"\n\
             #EndIf\n\
             );",
        "X = Type(\n\
             #If Server Then\n\
             \"CatalogTabularSection.Owner.Description\"\n\
             #Else\n\
             \"Number\" + Suffix\n\
             #EndIf\n\
             #If Server Then\n\
             // no concatenation\n\
             #EndIf\n\
             );",
        // Условия первого аргумента не относятся ко второму.
        "X = New TypeDescription(\n\
             #If A1 Or A2 Or A3 Or A4 Or A5 Or A6 Or A7 Or A8 Or A9 Or A10 \
             Or A11 Or A12 Or A13 Or A14 Or A15 Or A16 Or A17 Then\n\
             #EndIf\n\
             \"String\",\n\
             \"CatalogTabularSection.Owner.Description\"\n\
             );",
        // `#If … #Else`, разбитый на два блока со взаимоисключающими
        // условиями, в любом порядке блоков.
        "X = Type(\n\
             #If Server Then\n\
             \"CatalogTabularSection.Owner.Description\"\n\
             #EndIf\n\
             #If Not Server Then\n\
             \"Number\"\n\
             #EndIf\n\
             );",
        "X = Type(\n\
             #If Not Server Then\n\
             \"Number\"\n\
             #EndIf\n\
             #If Server Then\n\
             \"CatalogTabularSection.Owner.Description\"\n\
             #EndIf\n\
             );",
        "X = Type(\n\
             #Если Сервер Или ВнешнееСоединение Тогда\n\
             \"CatalogTabularSection.Owner.Description\"\n\
             #КонецЕсли\n\
             #If Not Server And Not ExternalConnection Then\n\
             \"Number\"\n\
             #EndIf\n\
             );",
        // Блок вокруг вызова исключает ветку со сцеплением.
        "#If Server Then\n\
             X = Type(\"CatalogTabularSection.Owner.Description\"\n\
             #If Not Server Then\n\
             + Suffix\n\
             #EndIf\n\
             );\n\
             #EndIf",
        // `;` в соседней ветке инструкцию с литералом не кончает.
        "#If Server Then\n\
             X = Type(\n\
             #Else\n\
             Z = 0;\n\
             X = Type(\n\
             #EndIf\n\
             \"CatalogTabularSection.Owner.Description\");",
        // Скобки в ветках, в обеих — конструктор типа.
        "#If Server Then\n\
             X = Type(\n\
             #Else\n\
             X = New TypeDescription(Base,\n\
             #EndIf\n\
             \"CatalogTabularSection.Owner.Description\");",
        // `#Insert` — обычный код, а не ветка.
        "#Insert\n\
             X = Type(\n\
             #EndInsert\n\
             \"CatalogTabularSection.Owner.Description\");",
        // Ближайший вызов — вложенный, литерал — аргумент внешнего.
        "#If Server Then\n\
             Y = 1;\n\
             #EndIf\n\
             X = New TypeDescription(Type(\"Number\"), \"CatalogTabularSection.Owner.Description\");",
        // Имя конструктора в обеих ветках, скобка общая.
        "#If Server Then\n\
             X = Type\n\
             #Else\n\
             X = Тип\n\
             #EndIf\n\
             (\"CatalogTabularSection.Owner.Description\");",
        // Вложенный `#If` с тем же условием в ветке аргумента.
        "X = Type(\n\
             #If Server Then\n\
             #If Server Then\n\
             \"CatalogTabularSection.Owner.Description\"\n\
             #EndIf\n\
             #Else\n\
             \"Number\"\n\
             #EndIf\n\
             );",
        // Условие, которое не разобрано, может быть ложным.
        "X = Type(\n\
             #If Not (Server Then\n\
             \"Number\"\n\
             #Else\n\
             \"CatalogTabularSection.Owner.Description\"\n\
             #EndIf\n\
             );",
        // Сцепление только там, где литерала нет.
        "X = Type(\n\
             #If Server Then\n\
             \"CatalogTabularSection.Owner.Description\"\n\
             #ElsIf Client Then\n\
             \"Number\"\n\
             #EndIf\n\
             #If Not Server Then\n\
             + Suffix\n\
             #EndIf\n\
             );",
    ] {
        let src = format!("{head}{body}\nEndProcedure");
        assert!(
            kinds(&src)
                .iter()
                .any(|(name, _, kind)| name == "Catalog.Owner" && *kind == "ref_type"),
            "{src}: {:?}",
            kinds(&src)
        );
    }
}

/// Случайные модули с `#If` вокруг процедуры, вокруг оператора, между
/// `Type` и скобкой и внутри аргумента, в том числе вложенными, против
/// развёртки препроцессора всего модуля по всем значениям символов. Эталон
/// не знает правила: каждая развёртка (строки директив и выключенных веток
/// пусты, номера строк те же) разобрана `extract_code_usages`, где
/// препроцессора уже нет. Ссылка ожидается, если её дают все развёртки, в
/// которых есть её строка, и такая развёртка есть. Модули, где какая-то
/// развёртка — неверный BSL (два операнда подряд, `+` в начале аргумента),
/// пропускаются.
#[test]
fn type_argument_matches_preprocessor_expansion() {
    const LITERAL: &str = "\"CatalogTabularSection.Products.Barcodes\"";
    const ATOMS: [&str; 6] = [LITERAL, LITERAL, "\"Number\"", "+ Suffix", "+ \"Part\"", ""];
    type Test = fn(&[bool; 3]) -> bool;
    const CONDITIONS: [(&str, Test); 8] = [
        ("Server", |v| v[0]),
        ("Not Server", |v| !v[0]),
        ("Клиент", |v| v[1]),
        ("НЕ Клиент", |v| !v[1]),
        ("ExternalConnection", |v| v[2]),
        ("Server And Not Client", |v| v[0] && !v[1]),
        ("Сервер ИЛИ ВнешнееСоединение", |v| v[0] || v[2]),
        ("Not (Server Or Client)", |v| !(v[0] || v[1])),
    ];
    /// Строки модуля: текст и ветки `(блок, ветка)` вокруг строки
    /// (`None` — строка препроцессора); условия веток блоков (`None` —
    /// `#Else`).
    type Guard = Vec<(usize, usize)>;
    type Body<'a> = dyn FnMut(&mut Gen, &mut Module, &[(usize, usize)]) + 'a;
    struct Module {
        lines: Vec<(String, Option<Guard>)>,
        blocks: Vec<Vec<Option<usize>>>,
    }
    struct Gen {
        seed: u64,
    }
    impl Gen {
        fn next(&mut self, m: usize) -> usize {
            self.seed = self
                .seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.seed >> 33) as usize % m
        }
        /// Блок `#If` из 1–3 веток, содержимое каждой даёт `body`.
        fn block(&mut self, m: &mut Module, guard: &[(usize, usize)], body: &mut Body) {
            let id = m.blocks.len();
            m.blocks.push(Vec::new());
            let count = 1 + self.next(3);
            for branch in 0..count {
                let condition = if branch > 0 && branch == count - 1 && self.next(2) == 0 {
                    None
                } else {
                    Some(self.next(CONDITIONS.len()))
                };
                let line = match condition {
                    None => "#Else".to_string(),
                    Some(k) if branch == 0 => format!("#If {} Then", CONDITIONS[k].0),
                    Some(k) => format!("#ElsIf {} Then", CONDITIONS[k].0),
                };
                m.lines.push((line, None));
                m.blocks[id].push(condition);
                let mut inner = guard.to_vec();
                inner.push((id, branch));
                body(self, m, &inner);
            }
            m.lines.push(("#EndIf".into(), None));
        }
        fn argument(&mut self, m: &mut Module, guard: &[(usize, usize)], depth: usize) {
            for _ in 0..1 + self.next(3) {
                if depth >= 2 || self.next(10) < 4 {
                    let atom = ATOMS[self.next(ATOMS.len())];
                    m.lines.push((atom.into(), Some(guard.to_vec())));
                } else {
                    self.block(m, guard, &mut |g, m, inner| g.argument(m, inner, depth + 1));
                }
            }
        }
        fn call(&mut self, m: &mut Module, guard: &[(usize, usize)]) {
            let head = ["X = Type", "X = Тип"][self.next(2)];
            m.lines.push((head.into(), Some(guard.to_vec())));
            if self.next(5) == 0 {
                self.block(m, guard, &mut |_, m, inner| {
                    m.lines.push(("// between".into(), Some(inner.to_vec())))
                });
            }
            m.lines.push(("(".into(), Some(guard.to_vec())));
            self.argument(m, guard, 0);
            m.lines.push((");".into(), Some(guard.to_vec())));
        }
        fn statements(&mut self, m: &mut Module, guard: &[(usize, usize)], depth: usize) {
            for _ in 0..1 + self.next(2) {
                match self.next(4) {
                    0 if depth < 2 => self.block(m, guard, &mut |g, m, inner| {
                        g.statements(m, inner, depth + 1)
                    }),
                    1 => m.lines.push(("Y = 1;".into(), Some(guard.to_vec()))),
                    _ => self.call(m, guard),
                }
            }
        }
        fn procedure(&mut self, m: &mut Module, guard: &[(usize, usize)]) {
            for line in [
                "Procedure P()",
                "Suffix = \"NamePart\";",
                "Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";",
            ] {
                m.lines.push((line.into(), Some(guard.to_vec())));
            }
            self.statements(m, guard, 0);
            m.lines.push(("EndProcedure".into(), Some(guard.to_vec())));
        }
    }
    let refs = |text: &str| -> HashSet<usize> {
        extract_code_usages(text)
            .into_iter()
            .filter(|u| u.usage_kind == "ref_type" && u.object_ref == "Catalog.Products")
            .map(|u| u.line)
            .collect()
    };
    let mut generator = Gen { seed: 20_261_209 };
    let mut checked = 0;
    let mut expected_refs = 0;
    while checked < 400 {
        let mut m = Module {
            lines: Vec::new(),
            blocks: Vec::new(),
        };
        if generator.next(4) == 0 {
            generator.block(&mut m, &[], &mut |g, m, inner| g.procedure(m, inner));
        } else {
            generator.procedure(&mut m, &[]);
        }
        let src: String = m.lines.iter().map(|(l, _)| format!("{l}\n")).collect();
        let mut expansions: Vec<(String, HashSet<usize>)> = Vec::new();
        let mut valid = true;
        for values in 0..8u8 {
            let v = [values & 1 != 0, values & 2 != 0, values & 4 != 0];
            let selected: Vec<Option<usize>> = m
                .blocks
                .iter()
                .map(|b| b.iter().position(|c| c.is_none_or(|k| CONDITIONS[k].1(&v))))
                .collect();
            let active = |guard: &Option<Guard>| {
                guard
                    .as_ref()
                    .is_some_and(|g| g.iter().all(|(b, k)| selected[*b] == Some(*k)))
            };
            let mut text = String::new();
            let mut lines = HashSet::new();
            // Аргумент вызова в развёртке: операнд, затем только `+ …`.
            let mut argument: Option<Vec<&str>> = None;
            for (no, (line, guard)) in m.lines.iter().enumerate() {
                if !active(guard) || line.is_empty() {
                    text.push('\n');
                    continue;
                }
                text.push_str(line);
                text.push('\n');
                lines.insert(no + 1);
                match line.as_str() {
                    "(" => argument = Some(Vec::new()),
                    ");" => {
                        let atoms = argument.take().unwrap_or_default();
                        valid &= atoms.first().is_some_and(|a| !a.starts_with('+'))
                            && atoms[1..].iter().all(|a| a.starts_with('+'));
                    }
                    l if l.starts_with("//") => {}
                    l => {
                        if let Some(atoms) = argument.as_mut() {
                            atoms.push(l);
                        }
                    }
                }
            }
            expansions.push((text, lines));
        }
        if !valid {
            continue;
        }
        checked += 1;
        let found: Vec<HashSet<usize>> = expansions.iter().map(|(t, _)| refs(t)).collect();
        let live: HashSet<usize> = expansions
            .iter()
            .flat_map(|(_, l)| l.iter().copied())
            .collect();
        let mut want: Vec<usize> = found
            .iter()
            .flatten()
            .copied()
            .filter(|line| {
                expansions
                    .iter()
                    .zip(&found)
                    .filter(|((_, lines), _)| lines.contains(line))
                    .all(|(_, refs)| refs.contains(line))
            })
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        want.sort_unstable();
        expected_refs += want.len();
        // Строки, которых нет ни в одной развёртке (мёртвый код), правило
        // `Type()` не касается.
        let mut got: Vec<usize> = refs(&src)
            .into_iter()
            .filter(|l| live.contains(l))
            .collect();
        got.sort_unstable();
        assert_eq!(got, want, "module:\n{src}");
    }
    assert!(expected_refs > 50, "{expected_refs}");
}

#[test]
fn tabular_type_alias_is_scoped_to_its_preprocessor_variants() {
    const QUERY: &str = "Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";";
    const TYPE: &str = "X = \"CatalogTabularSection.Products.Barcodes\";";
    for (src, expected) in [
        (format!("#Delete\n{QUERY}\n#EndDelete\n{TYPE}"), vec![4]),
        (
            format!("#If Server Then\n{QUERY}\n#Else\n{TYPE}\n#EndIf"),
            vec![4],
        ),
        (
            format!("#If Server And Not Server Then\n{QUERY}\n#EndIf\n{TYPE}"),
            vec![4],
        ),
        (format!("#If Server Then\n{QUERY}\n#EndIf\n{TYPE}"), vec![]),
        (
            format!(
                "#If Server Then\n{QUERY}\nX = Type(\"CatalogTabularSection.Products.Barcodes\");\n#Else\n{TYPE}\n#EndIf"
            ),
            vec![3, 5],
        ),
        (
            format!(
                "#If Server Then\nQ = \"SELECT 1 FROM Catalog.Products AS\";\n#Else\nQ = Q + \"CatalogTabularSection\";\n{TYPE}\n#EndIf"
            ),
            vec![5],
        ),
    ] {
        let actual: Vec<_> = extract_code_usages(&src)
            .into_iter()
            .filter(|row| row.usage_kind == "ref_type" && row.object_ref == "Catalog.Products")
            .map(|row| row.line)
            .collect();
        assert_eq!(actual, expected, "{src}");
    }
}

#[test]
fn preprocessor_condition_parses_operators_and_russian_names() {
    let sym = |name: &str| Condition::Symbol(name.to_string());
    assert_eq!(
        preprocessor_condition("#Если НЕ (Сервер ИЛИ Клиент) И ВебКлиент Тогда"),
        Some(Condition::All(vec![
            Condition::Not(Box::new(Condition::Any(vec![sym("server"), sym("client")]))),
            sym("webclient"),
        ]))
    );
    assert_eq!(
        preprocessor_condition("#If Server Or Client And WebClient Then"),
        Some(Condition::Any(vec![
            sym("server"),
            Condition::All(vec![sym("client"), sym("webclient")]),
        ]))
    );
    assert_eq!(preprocessor_condition("#Else"), Some(Condition::True));
    assert_eq!(preprocessor_condition("#If Not (Server Then"), None);
    assert_eq!(preprocessor_condition("#If Server"), None);
}

/// Псевдоним скрывает только поле в тексте запроса: литерал, который целиком
/// равен имени типа, остаётся ссылкой, даже если то же имя стоит после `AS`
/// в комментарии, в другом запросе или в соседнем аргументе.
#[test]
fn query_alias_does_not_hide_type_in_another_literal() {
    let ty = vec![("Catalog.Products".to_string(), None, "ref_type")];
    for src in [
        "// The old query introduced it as CatalogTabularSection.\n\
             T = Type(\"CatalogTabularSection.Products.Barcodes\");",
        "Q = \"SELECT CatalogTabularSection.Owner.Description FROM Catalog.Products AS CatalogTabularSection\";\n\
             T = Type(\"CatalogTabularSection.Products.Barcodes\");",
        "T = Type(\"CatalogTabularSection.Products.Barcodes\");\n\
             Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";",
        // Последняя инструкция процедуры и инструкция в ветке `Иначе` - без `;`.
        "Procedure A()\n\
             \tQ = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\"\n\
             EndProcedure\n\
             &AtServer\n\
             Procedure B()\n\
             \tT = Type(\"CatalogTabularSection.Products.Barcodes\")\n\
             EndProcedure",
        "If F Then\n\
             \tQ = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\"\n\
             Else\n\
             \tT = Type(\"CatalogTabularSection.Products.Barcodes\")\n\
             EndIf;",
        "If Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\" Then\n\
             \tT = Type(\"CatalogTabularSection.Products.Barcodes\")\n\
             EndIf;",
        "If F Then Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\" \
             Else T = Type(\"CatalogTabularSection.Products.Barcodes\") EndIf;",
        "For Each R In Find(\"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\") Do\n\
             \tT = Type(\"CatalogTabularSection.Products.Barcodes\")\n\
             EndDo;",
        "Function A(Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\") Export\n\
             \tReturn Type(\"CatalogTabularSection.Products.Barcodes\");\n\
             EndFunction",
        "Function F(\n\
             \tQ = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\") Export\n\
             \tReturn Type(\"CatalogTabularSection.Products.Barcodes\");\n\
             EndFunction",
        "#If Server Then\n\
             Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n\
             #Else\n\
             // Client: no query\n\
             #EndIf\n\
             T = Type(\"CatalogTabularSection.Products.Barcodes\");",
        "X = 1;\n\
             #If Server Then\n\
             Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n\
             #Else\n\
             T = Type(\"CatalogTabularSection.Products.Barcodes\");\n\
             #EndIf",
        "X = 1;\n\
             ~M:\n\
             #If Server Then\n\
             Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n\
             #Else\n\
             T = Type(\"CatalogTabularSection.Products.Barcodes\");\n\
             #EndIf",
        "Procedure P() Export\n\
             #If Server Then\n\
             \tQ = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n\
             #Else\n\
             \tT = Type(\"CatalogTabularSection.Products.Barcodes\");\n\
             #EndIf\n\
             EndProcedure",
        // Запрос и тип - аргументы одного вызова.
        "Process(\"SELECT CatalogTabularSection.Owner.Description FROM Catalog.Products AS CatalogTabularSection\", \
             Type(\"CatalogTabularSection.Products.Barcodes\"));",
        // Запрос и тип - в разных ветках одного присваивания.
        "Result =\n\
             #If Server Then\n\
             \tQuery(\"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\");\n\
             #Else\n\
             \tType(\"CatalogTabularSection.Products.Barcodes\");\n\
             #EndIf",
        // Тип в списке типов, в том числе с квалификаторами.
        "D = New TypeDescription(\"String, CatalogTabularSection.Products.Barcodes\");\n\
             Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";",
        "D = New TypeDescription(\"CatalogTabularSection.Products.Barcodes\", , Qualifiers);\n\
             Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";",
        "Процедура А()\n\
             \tЗ = \"ВЫБРАТЬ 1 ИЗ Справочник.Products КАК CatalogTabularSection\"\n\
             КонецПроцедуры\n\
             Процедура Б()\n\
             \tТ = Тип(\"CatalogTabularSection.Products.Barcodes\")\n\
             КонецПроцедуры",
        // Вызов конструктора типа, перенесённый на несколько строк.
        "Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n\
             T = Type(\n\
             \t\"CatalogTabularSection.Products.Barcodes\");",
        "Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n\
             T = Type(\"CatalogTabularSection.Products.Barcodes\"\n\
             );",
        "Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n\
             T = Type\n\
             (\n\
             \"CatalogTabularSection.Products.Barcodes\" // name\n\
             );",
        "Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n\
             T = Type( // name\n\
             \"CatalogTabularSection.Products.Barcodes\");",
        "З = \"ВЫБРАТЬ 1 ИЗ Справочник.Products КАК CatalogTabularSection\";\n\
             Т = Тип(\n\
             \"CatalogTabularSection.Products.Barcodes\"\n\
             );",
        "Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n\
             D = New TypeDescription(\n\
             \t\"CatalogTabularSection.Products.Barcodes\",\n\
             \t,\n\
             \tQualifiers);",
        "З = \"ВЫБРАТЬ 1 ИЗ Справочник.Products КАК СправочникТабличнаяЧасть\";\n\
             Т = Тип(\n\
             \"СправочникТабличнаяЧасть.Products.Barcodes\");",
        // Аргумент в ветках препроцессора: имя типа - литерал каждой ветки.
        "Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n\
             T = Type(\n\
             #If Server Then\n\
             \"CatalogTabularSection.Products.Barcodes\"\n\
             #Else\n\
             \"Number\"\n\
             #EndIf\n\
             );",
        "Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n\
             T = Type(\n\
             #If Server Then\n\
             \"Number\"\n\
             #Else\n\
             \"CatalogTabularSection.Products.Barcodes\"\n\
             #EndIf\n\
             );",
        "Suffix = \"\";\n\
             Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n\
             T = Type(\n\
             #If Server Then\n\
             \"CatalogTabularSection.Products.Barcodes\"\n\
             #Else\n\
             \"Number\" + Suffix\n\
             #EndIf\n\
             );",
        // Добавляемые и вычитаемые типы `TypeDescription`.
        "Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n\
             D = New TypeDescription(Base, \"CatalogTabularSection.Products.Barcodes\");",
        "Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n\
             D = New TypeDescription(Base, , \"CatalogTabularSection.Products.Barcodes\");",
        // `Factory.` в удалённом коде к вызову не относится.
        "Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n\
             T =\n\
             #Delete\n\
             Factory.\n\
             #EndDelete\n\
             Type(\"CatalogTabularSection.Products.Barcodes\");",
        "Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n\
             T = Type(\n\
             #If Server Then\n\
             \"CatalogTabularSection.Products.Barcodes\"\n\
             #ElsIf Client Then\n\
             \"Number\"\n\
             #Else\n\
             Name\n\
             #EndIf\n\
             );",
        "Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n\
             T = Type(\n\
             #Delete\n\
             \"Number\" + \"\" +\n\
             #EndDelete\n\
             \"CatalogTabularSection.Products.Barcodes\");",
        // Удалённое сцепление к аргументу не относится.
        "Suffix = \"\";\n\
             Q = \"SELECT 1 FROM Catalog.Products AS CatalogTabularSection\";\n\
             T = Type(\"CatalogTabularSection.Products.Barcodes\"\n\
             #Delete\n\
             + Suffix\n\
             #EndDelete\n\
             );",
        // Многострочный литерал перед вызовом не сдвигает номер литерала.
        "Q = \"SELECT 1\n\
             |FROM Catalog.Products AS CatalogTabularSection\";\n\
             T = Type(\n\
             \"CatalogTabularSection.Products.Barcodes\");",
    ] {
        let refs: Vec<_> = kinds(src)
            .into_iter()
            .filter(|(_, _, kind)| *kind == "ref_type")
            .collect();
        assert_eq!(refs, ty, "{src}");
    }
}

/// Псевдоним объявляют только литералы: комментарий поле не скрывает. Поле
/// с именем, похожим на тип табличной части, но без ссылки по нему, не
/// снимает соседние строки при отсечении псевдонимов.
#[test]
fn query_alias_declared_only_in_literals() {
    assert_eq!(
        kinds(
            "// FROM Catalog.Products AS CatalogTabularSection\n\
                 Q = \"SELECT CatalogTabularSection.Owner.Description FROM \" + T;"
        ),
        vec![("Catalog.Owner".to_string(), None, "ref_type")]
    );
    let src = "Q = \"ВЫБРАТЬ МояТабличнаяЧасть.Поле.Под, Справочник.Товары.Состав.Ссылка \
                   ИЗ Справочник.Товары.Состав КАК МояТабличнаяЧасть\";";
    let found = kinds(src);
    assert_eq!(
        found.iter().filter(|(_, _, kind)| *kind == "query").count(),
        2,
        "{found:?}"
    );
}

/// Английские суффиксы `RecordManager`, `ValueManager`, `TabularSection[Row]`
/// дают ссылку только у видов, где есть русская пара.
#[test]
fn en_partial_ref_suffixes_only_for_supported_kinds() {
    for src in [
        "T = Type(\"DocumentRecordManager.Order\");",
        "T = Type(\"EnumValueManager.Color\");",
        "T = Type(\"AccumulationRegisterTabularSection.Sales.Rows\");",
    ] {
        assert!(
            kinds(src).iter().all(|(_, _, kind)| *kind != "ref_type"),
            "{src}: {:?}",
            kinds(src)
        );
    }
    assert_eq!(
        kinds("T = Type(\"InformationRegisterRecordManager.Prices\");"),
        vec![("InformationRegister.Prices".to_string(), None, "ref_type")]
    );
    for f in META_FORMS {
        for (ru_suf, en_suf) in EN_REF_SUFFIXES_BY_RU {
            let supported = f
                .ref_types
                .contains(&format!("{}{}", f.ru_singular, ru_suf).as_str());
            let src = format!("T = Type(\"{}{}.Item.Part\");", f.en_singular, en_suf);
            let expected = if supported {
                vec![(format!("{}.Item", f.canonical), None, "ref_type")]
            } else {
                Vec::new()
            };
            assert_eq!(kinds(&src), expected, "{src}");
        }
    }
}

#[test]
fn ref_type_en_in_string() {
    let r = kinds("Т = Тип(\"DocumentRef.Заказ\");");
    assert_eq!(r, vec![("Document.Заказ".to_string(), None, "ref_type")]);
}

#[test]
fn query_path_with_tabular() {
    // Путь метаданных в тексте запроса: 3-й сегмент = имя ТЧ.
    let r = kinds("Запрос.Текст = \"ВЫБРАТЬ Ссылка ИЗ Документ.РеализацияТоваровУслуг.Товары\";");
    assert_eq!(
        r,
        vec![(
            "Document.РеализацияТоваровУслуг".to_string(),
            Some("Товары".to_string()),
            "query"
        )]
    );
}

#[test]
fn query_path_head_only() {
    let r = kinds("Текст = \"ИЗ Справочник.Номенклатура КАК Н\";");
    assert_eq!(r, vec![("Catalog.Номенклатура".to_string(), None, "query")]);
}

#[test]
fn escaped_quote_keeps_string_intact() {
    // "" — экранированная кавычка, строка не закрывается раньше времени.
    let r = kinds("А = \"x\"\"y\"; Док = Документы.Заказ.Создать();");
    assert_eq!(r, vec![("Document.Заказ".to_string(), None, "manager")]);
}

#[test]
fn multiline_string_literal() {
    // Многострочный литерал запроса: путь на 2-й физической строке.
    let src = "Запрос.Текст =\n\"ВЫБРАТЬ * ИЗ Документ.Заказ\nГДЕ Истина\";";
    let r = extract_code_usages(src);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].object_ref, "Document.Заказ");
    assert_eq!(r[0].usage_kind, "query");
    assert_eq!(r[0].line, 2, "путь на 2-й физической строке литерала");
}

/// Обращения вида `(объект, вид, строка)` — для проверок по строкам модуля.
fn located(src: &str) -> Vec<(String, &'static str, usize)> {
    extract_code_usages(src)
        .into_iter()
        .map(|u| (u.object_ref, u.usage_kind, u.line))
        .collect()
}

#[test]
fn commented_query_lines_are_not_usages() {
    // #142: соединение закомментировано в тексте запроса и в самом модуле.
    for commented in [
        "\t|\t// СОЕДИНЕНИЕ Справочник.Скидки КАК С",
        "//\t|\tСОЕДИНЕНИЕ Справочник.Скидки КАК С",
        "\t// |\tСОЕДИНЕНИЕ Справочник.Скидки КАК С",
    ] {
        let src = format!(
            "Т =\n\"ВЫБРАТЬ * ИЗ Справочник.Товары КАК Т\n{commented}\n\t|\tСОЕДИНЕНИЕ Справочник.Цены КАК Ц\";"
        );
        assert_eq!(
            located(&src),
            vec![
                ("Catalog.Товары".to_string(), "query", 2),
                ("Catalog.Цены".to_string(), "query", 4),
            ],
            "{commented}"
        );
    }
}

#[test]
fn query_before_trailing_comment_is_kept() {
    let src = "Т =\n\"ВЫБРАТЬ *\n|ИЗ Справочник.Товары КАК Т // вместо Справочник.Скидки\n|\";";
    assert_eq!(
        located(src),
        vec![("Catalog.Товары".to_string(), "query", 3)]
    );
}

#[test]
fn quotes_in_commented_module_line_do_not_close_the_literal() {
    // Кавычка закомментированной строки не закрывает литерал: иначе строка 4
    // читалась бы как код, а код после литерала — как его текст.
    let src = "Т =\n\"ВЫБРАТЬ * ИЗ Справочник.Товары КАК Т\n//|ГДЕ Т.Код = \"\n\
                   |СОЕДИНЕНИЕ Справочник.Цены КАК Ц\";\nД = Документы.Заказ.Создать();";
    assert_eq!(
        located(src),
        vec![
            ("Catalog.Товары".to_string(), "query", 2),
            ("Catalog.Цены".to_string(), "query", 4),
            ("Document.Заказ".to_string(), "manager", 5),
        ]
    );
}

#[test]
fn query_comment_does_not_hide_the_closing_quote() {
    // `//` в тексте запроса — комментарий запроса, а не модуля.
    let src = "Т =\n\"ВЫБРАТЬ 1\n|// ИЗ Справочник.Скидки\"; Д = Документы.Заказ.Создать();";
    assert_eq!(
        located(src),
        vec![("Document.Заказ".to_string(), "manager", 3)]
    );
}

#[test]
fn slashes_in_query_constant_are_not_a_comment() {
    let src = "Т =\n\"ВЫБРАТЬ\n|\"\"http://a\"\" КАК Адрес ИЗ Справочник.Товары КАК Т\";";
    assert_eq!(
        located(src),
        vec![("Catalog.Товары".to_string(), "query", 3)]
    );
}

#[test]
fn unknown_collection_skipped() {
    // Не-метаданная коллекция (СписокЗаказов) и примитивы не дают рёбер.
    assert!(kinds("Список.Количество();").is_empty());
    assert!(kinds("Х = 1.5;").is_empty());
}

#[test]
fn object_ref_accepts_plural_type_forms() {
    // Папка выгрузки и менеджер коллекции — множественное число; в индексе
    // связей, обращений и прав тип хранится в единственном.
    for (input, expected) in [
        ("Documents.ЗаказКлиента", "Document.ЗаказКлиента"),
        ("Документы.ЗаказКлиента", "Document.ЗаказКлиента"),
        ("documents.ЗаказКлиента", "Document.ЗаказКлиента"),
        ("РегистрыСведений.Цены", "InformationRegister.Цены"),
        (
            "ChartsOfAccounts.Хозрасчетный",
            "ChartOfAccounts.Хозрасчетный",
        ),
        // Типы без менеджера коллекции — по папке выгрузки.
        (
            "CommonModules.ОбщегоНазначения",
            "CommonModule.ОбщегоНазначения",
        ),
        ("Roles.ПолныеПрава", "Role.ПолныеПрава"),
        // Единственное число и незнакомый тип остаются как были.
        ("Документ.ЗаказКлиента", "Document.ЗаказКлиента"),
        ("Document.ЗаказКлиента", "Document.ЗаказКлиента"),
        (
            "CommonModule.ОбщегоНазначения",
            "CommonModule.ОбщегоНазначения",
        ),
        ("Заказы.ЗаказКлиента", "Заказы.ЗаказКлиента"),
    ] {
        assert_eq!(normalize_object_ref(input), expected, "{input}");
    }
}

#[test]
fn sql_literal_equal_to_object_ref_gets_english_type() {
    for (sql, expected, from, to) in [
        (
            "SELECT 1 FROM metadata_code_usages WHERE object_ref = 'Документ.ЗаказКлиента'",
            "SELECT 1 FROM metadata_code_usages WHERE object_ref = 'Document.ЗаказКлиента'",
            "'Документ.ЗаказКлиента'",
            "'Document.ЗаказКлиента'",
        ),
        // Формы и модули хранят папку выгрузки — множественное число.
        (
            "SELECT 1 FROM metadata_forms WHERE owner_full_name='Документы.ЗаказКлиента'",
            "SELECT 1 FROM metadata_forms WHERE owner_full_name='Documents.ЗаказКлиента'",
            "'Документы.ЗаказКлиента'",
            "'Documents.ЗаказКлиента'",
        ),
        // Шаблон LIKE по ссылке целиком — тоже ссылка на объект.
        (
            "SELECT 1 FROM data_links WHERE to_object LIKE 'Справочник.Заказ%'",
            "SELECT 1 FROM data_links WHERE to_object LIKE 'Catalog.Заказ%'",
            "'Справочник.Заказ%'",
            "'Catalog.Заказ%'",
        ),
        // Двойные кавычки SQLite читает как строку, если такого имени нет.
        (
            "SELECT 1 FROM data_links WHERE to_object = \"РегистрСведений.Цены\"",
            "SELECT 1 FROM data_links WHERE to_object = \"InformationRegister.Цены\"",
            "\"РегистрСведений.Цены\"",
            "\"InformationRegister.Цены\"",
        ),
    ] {
        let (normalized, replaced) = normalize_sql_object_refs(sql);
        assert_eq!(normalized, expected);
        assert_eq!(replaced, vec![(from.to_string(), to.to_string())]);
    }
}

#[test]
fn sql_literal_with_other_text_is_left_as_written() {
    for sql in [
        // Русский тип в коде модуля: замена внутри шаблона обнуляла поиск.
        "SELECT count(*) FROM functions WHERE body LIKE '%ОткрытьФорму(\"Документ.%'",
        "SELECT count(*) FROM functions WHERE body LIKE '%= \"Справочник.%'",
        "SELECT count(*) FROM functions WHERE body LIKE \"%Тип('Документ.%\"",
        // Экранированная кавычка внутри литерала литерал не закрывает.
        "SELECT count(*) FROM functions WHERE body LIKE '%''Документ.%'",
        // Комментарии и имена в скобках и обратных кавычках — не литералы.
        "SELECT 1 -- 'Документ.ЗаказКлиента'\nFROM files",
        "SELECT 1 /* 'Документ.ЗаказКлиента' */ FROM files",
        "SELECT 1 AS ['Документ.X'], 2 AS `'Документ.X'` FROM files",
        // Незнакомый тип и английский тип.
        "SELECT 1 FROM data_links WHERE to_object = 'Заказ.Клиента'",
        "SELECT 1 FROM data_links WHERE to_object = 'Document.ЗаказКлиента'",
        // Незакрытый литерал — запрос уйдёт в SQLite как есть и вернёт ошибку.
        "SELECT 1 FROM data_links WHERE to_object = 'Документ.ЗаказКлиента",
    ] {
        let (normalized, replaced) = normalize_sql_object_refs(sql);
        assert_eq!(normalized, sql);
        assert!(replaced.is_empty(), "{sql}: {replaced:?}");
    }
}

#[test]
fn sql_normalization_touches_only_prefixes_of_quoted_tokens() {
    // В одном запросе: ссылка на объект заменяется, шаблон по коду — нет.
    let (normalized, replaced) = normalize_sql_object_refs(
        "SELECT 1 FROM metadata_code_usages u JOIN functions f ON f.id = u.id \
             WHERE u.object_ref IN ('Документ.Заказ', 'Справочник.Валюты') \
             AND f.body LIKE '%\"Документ.Заказ\"%'",
    );
    assert_eq!(
        normalized,
        "SELECT 1 FROM metadata_code_usages u JOIN functions f ON f.id = u.id \
             WHERE u.object_ref IN ('Document.Заказ', 'Catalog.Валюты') \
             AND f.body LIKE '%\"Документ.Заказ\"%'"
    );
    assert_eq!(replaced.len(), 2);
}

#[test]
fn sql_normalization_preserves_compound_suffixes_and_prefix_literals() {
    for (from, to) in [
        ("'Отчет.X.Template.Y'", "'Report.X.Template.Y'"),
        ("'Справочник.Организации.%'", "'Catalog.Организации.%'"),
        ("'Документ.'", "'Document.'"),
    ] {
        let (query, replaced) = normalize_sql_object_refs(&format!("SELECT {from} || ''"));
        assert_eq!(query, format!("SELECT {to} || ''"));
        assert_eq!(replaced, vec![(from.to_owned(), to.to_owned())]);
    }
}

#[test]
fn register_irregular_plural() {
    let r = kinds("РегистрыСведений.КурсыВалют.СоздатьНаборЗаписей();");
    assert_eq!(
        r,
        vec![(
            "InformationRegister.КурсыВалют".to_string(),
            None,
            "manager"
        )]
    );
}

#[test]
fn query_usages_keep_virtual_tables_out_of_member_path() {
    // Регистр бухгалтерии: третий сегмент `Остатки` — виртуальная таблица
    // платформы, а не табличная часть, поэтому член объекта не пишется.
    let r = qkinds("ИЗ РегистрБухгалтерии.Хозрасчетный.Остатки КАК Остатки");
    assert_eq!(
        r,
        vec![("AccountingRegister.Хозрасчетный".to_string(), None, "query")]
    );
    // Английское написание виртуальной таблицы — тоже не член объекта.
    let r = extract_query_usages("ИЗ AccountingRegister.Хозрасчетный.Balance КАК Остатки");
    assert_eq!(r[0].object_ref, "AccountingRegister.Хозрасчетный");
    assert_eq!(r[0].member_path, None);

    // Справочник без третьего сегмента.
    let r = qkinds("ВЫБРАТЬ Ссылка ИЗ Справочник.Контрагенты");
    assert_eq!(r, vec![("Catalog.Контрагенты".to_string(), None, "query")]);

    // Документ с табличной частью: третий сегмент — член объекта.
    let r = qkinds("ВЫБРАТЬ Номенклатура ИЗ Документ.РеализацияТоваров.Товары");
    assert_eq!(
        r,
        vec![(
            "Document.РеализацияТоваров".to_string(),
            Some("Товары".to_string()),
            "query"
        )]
    );

    // Номер строки — физический, по переводам строк текста запроса.
    let r = extract_query_usages("ВЫБРАТЬ\nСсылка\nИЗ Справочник.Организации");
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].line, 3);
    assert_eq!(r[0].usage_kind, "query");
}

/// #127: запрос, оборванный на точке после имени, не паникует (лексемы
/// за концом массива нет) и даёт то, что успело собраться до точки.
#[test]
fn query_paths_cut_at_trailing_dot_do_not_panic() {
    // Двухсегментное имя без второго сегмента: пути нет.
    assert!(qkinds("ВЫБРАТЬ * ИЗ Справочник.").is_empty());
    // Двухсегментное имя с точкой в конце: полный путь из двух сегментов.
    assert_eq!(
        qkinds("ВЫБРАТЬ * ИЗ Справочник.Номенклатура."),
        vec![("Catalog.Номенклатура".to_string(), None, "query")]
    );
    // Трёхсегментное и оборванное четвёртым сегментом.
    let member = vec![(
        "Document.Заказ".to_string(),
        Some("Товары".to_string()),
        "query",
    )];
    assert_eq!(qkinds("ВЫБРАТЬ * ИЗ Документ.Заказ.Товары."), member);
    assert_eq!(
        qkinds("ВЫБРАТЬ * ИЗ Документ.Заказ.Товары.Номенклатура."),
        member
    );
    // Контроль: после обычной точки код продолжается — ссылки прежние.
    assert_eq!(
        qkinds("ВЫБРАТЬ * ИЗ Документ.Заказ.Товары КАК Т ГДЕ Т.Ссылка = &Ссылка"),
        member
    );
    assert_eq!(
        qkinds("ВЫБРАТЬ * ИЗ Справочник.Номенклатура. КАК Т"),
        vec![("Catalog.Номенклатура".to_string(), None, "query")]
    );
    // Комментарий и литерал с оборванным именем — как прежде.
    assert_eq!(
        qkinds("ВЫБРАТЬ * ИЗ Справочник.Номенклатура // Документ.Заказ.\n"),
        vec![
            ("Catalog.Номенклатура".to_string(), None, "query"),
            ("Document.Заказ".to_string(), None, "query"),
        ]
    );
    assert_eq!(
        qkinds("ВЫБРАТЬ \"Документ.\" ИЗ Справочник.Номенклатура"),
        vec![("Catalog.Номенклатура".to_string(), None, "query")]
    );
}

/// #127: поле псевдонима таблицы (`Документ.Дата` при `КАК Документ`) —
/// не объект `Document.Дата`; источник `Документ.Invoice` сохраняется,
/// в том числе когда псевдоним объявлен после использования.
#[test]
fn query_alias_fields_are_not_objects() {
    let q = "ВЫБРАТЬ\n\tДокумент.Дата КАК Дата,\n\tДокумент.Ссылка.Номер\nИЗ\n\tДокумент.Invoice КАК Документ";
    assert_eq!(
        qkinds(q),
        vec![("Document.Invoice".to_string(), None, "query")]
    );
    // Английское написание и Unicode-имя псевдонима в другом регистре.
    let q = "SELECT Document.Date FROM Document.Invoice AS document";
    assert_eq!(
        qkinds(q),
        vec![("Document.Invoice".to_string(), None, "query")]
    );
    let q = "ВЫБРАТЬ ДОКУМЕНТ.Дата ИЗ Документ.Счет КАК документ";
    assert_eq!(
        qkinds(q),
        vec![("Document.Счет".to_string(), None, "query")]
    );
    // Тип после ССЫЛКА, в ВЫРАЗИТЬ и ЗНАЧЕНИЕ остаётся объектом.
    let q = "ВЫБРАТЬ ВЫРАЗИТЬ(Документ.Основание КАК Документ.Заказ) КАК Основание \
                 ИЗ Документ.Встреча.Участники КАК Документ \
                 ГДЕ Документ.Контакт ССЫЛКА Справочник.Партнеры \
                 И Документ.Вид = ЗНАЧЕНИЕ(Перечисление.Виды.Первый)";
    assert_eq!(
        qkinds(q),
        vec![
            ("Document.Заказ".to_string(), None, "query"),
            (
                "Document.Встреча".to_string(),
                Some("Участники".to_string()),
                "query"
            ),
            ("Catalog.Партнеры".to_string(), None, "query"),
            ("Enum.Виды".to_string(), Some("Первый".to_string()), "query"),
        ]
    );
    // Запятая в перечне таблиц открывает источник.
    let q = "ВЫБРАТЬ 1 ИЗ Справочник.А КАК Справочник, Справочник.Б КАК Б";
    assert_eq!(
        qkinds(q),
        vec![
            ("Catalog.А".to_string(), None, "query"),
            ("Catalog.Б".to_string(), None, "query"),
        ]
    );
}

/// Области видимости: псевдоним подзапроса не виден снаружи, псевдоним
/// внешнего запроса виден в подзапросе; пакет и части объединения —
/// отдельные области.
#[test]
fn query_alias_scopes() {
    // Внутри подзапроса `Документ` — псевдоним, снаружи `Вложенный`.
    let q = "ВЫБРАТЬ Вложенный.Дата ИЗ (ВЫБРАТЬ Документ.Дата КАК Дата \
                 ИЗ Документ.Invoice КАК Документ) КАК Вложенный";
    assert_eq!(
        qkinds(q),
        vec![("Document.Invoice".to_string(), None, "query")]
    );
    // Псевдоним внешнего запроса виден в коррелированном подзапросе.
    let q = "ВЫБРАТЬ 1 ИЗ Документ.Заказ КАК Документ ГДЕ Документ.Ссылка В \
                 (ВЫБРАТЬ Т.Ссылка ИЗ Документ.Счет КАК Т ГДЕ Т.Основание = Документ.Ссылка)";
    assert_eq!(
        qkinds(q),
        vec![
            ("Document.Заказ".to_string(), None, "query"),
            ("Document.Счет".to_string(), None, "query"),
        ]
    );
    // Псевдоним первого запроса пакета во втором не действует.
    let q = "ВЫБРАТЬ 1 ИЗ Документ.Заказ КАК Документ;\nВЫБРАТЬ Документ.Счет.Номер";
    assert_eq!(
        qkinds(q),
        vec![
            ("Document.Заказ".to_string(), None, "query"),
            (
                "Document.Счет".to_string(),
                Some("Номер".to_string()),
                "query"
            ),
        ]
    );
    // Каждая часть объединения — своя область; источники обеих частей целы.
    let q = "ВЫБРАТЬ Документ.Дата ИЗ Документ.Встреча КАК Документ \
                 ОБЪЕДИНИТЬ ВСЕ ВЫБРАТЬ Документ.Дата ИЗ Документ.Звонок КАК Документ";
    assert_eq!(
        qkinds(q),
        vec![
            ("Document.Встреча".to_string(), None, "query"),
            ("Document.Звонок".to_string(), None, "query"),
        ]
    );
}

/// Регистр и его виртуальная таблица с параметрами: источник цел, путь
/// внутри параметров виртуальной таблицы — поле псевдонима.
#[test]
fn query_alias_keeps_register_virtual_table() {
    let q = "ВЫБРАТЬ РегистрСведений.Цена ИЗ \
                 РегистрСведений.Цены.СрезПоследних(&Дата, Вид = &Вид) КАК РегистрСведений \
                 ЛЕВОЕ СОЕДИНЕНИЕ РегистрНакопления.Остатки.Остатки(, Склад В (ВЫБРАТЬ 1)) КАК О \
                 ПО О.Номенклатура = РегистрСведений.Номенклатура";
    assert_eq!(
        qkinds(q),
        vec![
            ("InformationRegister.Цены".to_string(), None, "query"),
            ("AccumulationRegister.Остатки".to_string(), None, "query"),
        ]
    );
    // Комментарий и параметр разбираются как раньше.
    let q = "ВЫБРАТЬ &Документ.Дата // ИЗ Справочник.Старый\nИЗ Справочник.Новый КАК Документ";
    assert_eq!(
        qkinds(q),
        vec![
            ("Catalog.Старый".to_string(), None, "query"),
            ("Catalog.Новый".to_string(), None, "query"),
        ]
    );
}

// ── template_call / common_template_call (Требование 2 ТЗ, C2) ──────────

#[test]
fn template_call_from_literal() {
    let r = extract_extra_usages("Схема = ПолучитьМакет(\"ПФ_MXL_Вакансия\");", None);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].object_ref, "Template");
    assert_eq!(r[0].object_ref_key, "template");
    assert_eq!(r[0].member_path.as_deref(), Some("ПФ_MXL_Вакансия"));
    assert_eq!(r[0].usage_kind, "template_call");
    assert_eq!(r[0].line, 1);
}

#[test]
fn common_template_call_from_literal() {
    let r = extract_extra_usages("Макет = ПолучитьОбщийМакет(\"ОбщаяПечатнаяФорма\");", None);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].object_ref, "CommonTemplate.ОбщаяПечатнаяФорма");
    assert_eq!(r[0].object_ref_key, "commontemplate.общаяпечатнаяформа");
    assert_eq!(r[0].member_path.as_deref(), Some("ОбщаяПечатнаяФорма"));
    assert_eq!(r[0].usage_kind, "common_template_call");
}

#[test]
fn template_calls_accept_case_space_and_both_kinds_on_one_line() {
    let r = extract_extra_usages(
        "А = получитьмакет ( \"Первый\" ); Б = ПолучитьОбщийМакет(\"Второй\");",
        None,
    );
    let got: Vec<(&str, Option<&str>)> = r
        .iter()
        .map(|u| (u.usage_kind, u.member_path.as_deref()))
        .collect();
    assert_eq!(
        got,
        vec![
            ("template_call", Some("Первый")),
            ("common_template_call", Some("Второй")),
        ]
    );
}

#[test]
fn template_calls_ignored_outside_real_code_or_without_single_literal() {
    // Комментарий.
    assert!(extra_kinds("// ПолучитьМакет(\"X\")").is_empty());
    // Внутри строкового литерала — это текст, а не вызов.
    assert!(extract_extra_usages("С = \"ПолучитьМакет(\"\"X\"\")\";", None).is_empty());
    // Аргумент — не один литерал: переменная, склейка, второй аргумент.
    assert!(extra_kinds("ПолучитьМакет(Имя)").is_empty());
    assert!(extra_kinds("ПолучитьМакет(\"X\" + Суффикс)").is_empty());
    assert!(extra_kinds("ПолучитьМакет(\"X\", Параметр)").is_empty());
    // Не наш вызов, лишь похожее имя.
    assert!(extra_kinds("МойПолучитьМакет(\"X\")").is_empty());
    // Пустой литерал и имя с пробелом — не идентификатор макета.
    assert!(extra_kinds("ПолучитьМакет(\"\")").is_empty());
    assert!(extra_kinds("ПолучитьМакет(\"Два слова\")").is_empty());
}

/// Метод-форма с менеджер-приёмником: владелец известен сразу (A1).
#[test]
fn template_call_via_manager_resolves_owner_from_receiver() {
    let r = extract_extra_usages("Схема = Справочники.Вакансии.ПолучитьМакет(\"ПФ\");", None);
    // Строка даёт и `manager` (Справочники.Вакансии), и сам вызов макета.
    let tpl: Vec<&Usage> = r
        .iter()
        .filter(|u| u.usage_kind.starts_with("template"))
        .collect();
    assert_eq!(tpl.len(), 1, "{r:?}");
    assert_eq!(tpl[0].usage_kind, "template_call_via_manager");
    assert_eq!(tpl[0].object_ref, "Catalog.Вакансии");
    assert_eq!(tpl[0].object_ref_key, "catalog.вакансии");
    assert_eq!(tpl[0].member_path.as_deref(), Some("ПФ"));

    // EN-коллекция в одну папку выгрузки.
    let r = extract_extra_usages("Схема = Catalogs.Вакансии.ПолучитьМакет(\"ПФ\");", None);
    let tpl = r
        .iter()
        .find(|u| u.usage_kind.starts_with("template"))
        .expect("метод-форма извлечена");
    assert_eq!(tpl.object_ref, "Catalog.Вакансии");
    assert_eq!(tpl.usage_kind, "template_call_via_manager");
}

/// Метод-форма с нераспознанным приёмником — непокрытая форма (A1/A2).
#[test]
fn template_call_via_receiver_is_counted_not_resolved() {
    let r = extract_extra_usages("Схема = ОбъектПеременная.ПолучитьМакет(\"Y\");", None);
    assert_eq!(r.len(), 1, "{r:?}");
    assert_eq!(r[0].usage_kind, "template_call_via_receiver");
    assert_eq!(r[0].object_ref, "Template");
    assert_eq!(r[0].object_ref_key, "template");
    assert_eq!(r[0].member_path.as_deref(), Some("Y"));
}

/// `Метаданные.Справочники.X` — не вызов макета и не менеджер-приёмник.
#[test]
fn metadata_prefix_does_not_confuse_manager_receiver() {
    // Обращение к метаданным без вызова макета: template-строк нет вовсе.
    let r = extract_extra_usages(
        "Если Метаданные.Справочники.Вакансии.Существует() Тогда",
        None,
    );
    assert!(
        r.iter().all(|u| !u.usage_kind.starts_with("template")),
        "Метаданные.Справочники.X не должен давать вызов макета: {r:?}"
    );
    // Вызов через `Метаданные.Справочники.X`: первый идентификатор цепочки
    // `Метаданные` не менеджер → владелец НЕ приписывается (непокрытая форма).
    let r = extract_extra_usages(
        "С = Метаданные.Справочники.Вакансии.ПолучитьМакет(\"Y\");",
        None,
    );
    let tpl: Vec<&Usage> = r
        .iter()
        .filter(|u| u.usage_kind.starts_with("template"))
        .collect();
    assert_eq!(tpl.len(), 1, "{r:?}");
    assert_eq!(tpl[0].usage_kind, "template_call_via_receiver");
}

#[test]
fn template_call_marker_does_not_break_neighbour_usages() {
    // Маркер литерала не должен ломать соседние извлечения на той же строке.
    // Здесь нужен весь набор индексатора: `manager` даёт базовый разбор,
    // `template_call` — дополнительные каналы.
    let r = extract_code_usages_for_index(
        "Док = Документы.Заказ.СоздатьДокумент(); Схема = ПолучитьМакет(\"Макет1\");",
        None,
    );
    let kinds_got: Vec<&str> = r.iter().map(|u| u.usage_kind).collect();
    assert!(kinds_got.contains(&"manager"), "{r:?}");
    assert!(kinds_got.contains(&"template_call"), "{r:?}");
}

#[test]
fn template_call_line_number_is_physical() {
    let src = "А = 1;\n\nБ = ПолучитьМакет(\"Макет\");";
    let r = extract_extra_usages(src, None);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].line, 3);
}

/// Выравнивание маркеров и `strings` на строке с продолжением
/// многострочного литерала (маркер продолжения идёт в начале строки).
#[test]
fn template_call_after_multiline_string_matches_its_own_literal() {
    let src = "Текст = \"начало\nпродолжение\"; Схема = ПолучитьМакет(\"Цель\");";
    let r = extract_extra_usages(src, None);
    assert_eq!(r.len(), 1, "{r:?}");
    assert_eq!(r[0].usage_kind, "template_call");
    assert_eq!(r[0].member_path.as_deref(), Some("Цель"));
    assert_eq!(r[0].line, 2);
}

// ── резолв владельца макета при индексации ──────────────────────────────

/// Английский вариант языка: `GetTemplate` / `GetCommonTemplate` и приёмники
/// `ThisObject` / `Object` — те же каналы, что у русских форм.
#[test]
fn english_template_calls_use_the_same_channels() {
    let owner = Some("Document.SalesOrder");
    let r = extract_extra_usages("Template = GetTemplate(\"PF\");", owner);
    assert_eq!(r.len(), 1, "{r:?}");
    assert_eq!(r[0].object_ref, "Document.SalesOrder.Template.PF");
    assert_eq!(r[0].usage_kind, "template_call");

    let r = extract_extra_usages("Template = GetCommonTemplate(\"Invoice\");", owner);
    assert_eq!(r.len(), 1, "{r:?}");
    assert_eq!(r[0].object_ref, "CommonTemplate.Invoice");
    assert_eq!(r[0].usage_kind, "common_template_call");

    for src in [
        "Template = ThisObject.GetTemplate(\"PF\");",
        "Template = Object.gettemplate(\"PF\");",
    ] {
        let r = extract_extra_usages(src, owner);
        let tpl = r
            .iter()
            .find(|u| u.usage_kind.starts_with("template"))
            .unwrap_or_else(|| panic!("вызов макета не найден: {src}"));
        assert_eq!(tpl.object_ref, "Document.SalesOrder.Template.PF", "{src}");
        assert_eq!(tpl.usage_kind, "template_call", "{src}");
    }

    let r = extract_extra_usages("Template = Catalogs.Products.GetTemplate(\"Label\");", None);
    let tpl = r
        .iter()
        .find(|u| u.usage_kind == "template_call_via_manager")
        .unwrap_or_else(|| panic!("метод-форма через менеджер: {r:?}"));
    assert_eq!(tpl.object_ref, "Catalog.Products");
    assert_eq!(tpl.member_path.as_deref(), Some("Label"));
}

/// Владелец модуля известен: голая форма пишется РАЗРЕШЁННОЙ ссылкой —
/// тогда её видят и рецепт `bsl_sql`, и `find_references`, и паспорт объекта.
#[test]
fn template_call_resolves_owner_from_module_path() {
    let r = extract_extra_usages("Схема = ПолучитьМакет(\"ПФ\");", Some("Catalog.Вакансии"));
    assert_eq!(r.len(), 1, "{r:?}");
    assert_eq!(r[0].object_ref, "Catalog.Вакансии.Template.ПФ");
    assert_eq!(r[0].object_ref_key, "catalog.вакансии.template.пф");
    assert_eq!(r[0].member_path.as_deref(), Some("ПФ"));
    assert_eq!(r[0].usage_kind, "template_call");
}

/// Приёмник-сам-объект (`ЭтотОбъект`, `Объект`): владелец макета — владелец модуля.
#[test]
fn template_call_resolves_self_receiver() {
    for src in [
        "Схема = ЭтотОбъект.ПолучитьМакет(\"ПФ\");",
        "Схема = Объект.ПолучитьМакет(\"ПФ\");",
    ] {
        let r = extract_extra_usages(src, Some("Document.Заказ"));
        let tpl = r
            .iter()
            .find(|u| u.usage_kind.starts_with("template"))
            .unwrap_or_else(|| panic!("вызов макета не найден: {src}"));
        assert_eq!(tpl.object_ref, "Document.Заказ.Template.ПФ", "{src}");
        assert_eq!(tpl.usage_kind, "template_call", "{src}");
    }
}

/// Без владельца модуля ссылка остаётся парой — резолв отдан потребителю.
#[test]
fn template_call_without_owner_stays_unresolved_pair() {
    let r = extract_extra_usages("Схема = ПолучитьМакет(\"ПФ\");", None);
    assert_eq!(r.len(), 1, "{r:?}");
    assert_eq!(r[0].object_ref, "Template");
    assert_eq!(r[0].object_ref_key, "template");
    assert_eq!(r[0].member_path.as_deref(), Some("ПФ"));
    assert_eq!(r[0].usage_kind, "template_call");
}

/// Общий макет разрешается всегда: имя уникально в конфигурации, владелец не
/// нужен — даже у метод-формы с нераспознанным приёмником.
#[test]
fn common_template_call_is_always_resolved() {
    let r = extract_extra_usages(
        "М = Переменная.ПолучитьОбщийМакет(\"ОбщаяПечатнаяФорма\");",
        None,
    );
    assert_eq!(r.len(), 1, "{r:?}");
    assert_eq!(r[0].object_ref, "CommonTemplate.ОбщаяПечатнаяФорма");
    assert_eq!(r[0].usage_kind, "common_template_call");
}

/// Путь модуля → владелец: раскладка выгрузки, модули форм и расширения.
#[test]
fn owner_ref_from_path_covers_dump_layouts() {
    assert_eq!(
        owner_ref_from_path("base/Catalogs/Вакансии/Ext/ManagerModule.bsl").as_deref(),
        Some("Catalog.Вакансии")
    );
    assert_eq!(
        owner_ref_from_path("base/Catalogs/Вакансии/Forms/ФормаЭлемента/Ext/Form/Module.bsl")
            .as_deref(),
        Some("Catalog.Вакансии")
    );
    assert_eq!(
        owner_ref_from_path("extensions/Расш/Documents/Заказ/Ext/ObjectModule.bsl").as_deref(),
        Some("Document.Заказ")
    );
    assert_eq!(
        owner_ref_from_path("base/Reports/Отчёт/Ext/ObjectModule.bsl").as_deref(),
        Some("Report.Отчёт")
    );
    // Общий модуль макетов не имеет — владельца нет.
    assert_eq!(
        owner_ref_from_path("CommonModules/ОбщегоНазначения/Ext/Module.bsl"),
        None
    );
}

/// Нелитеральный аргумент `ПолучитьМакет(Выражение)`: цель неизвестна, но
/// владелец известен — строка-маркер, по которой его макеты попадают в корзину
/// вычисляемых ссылок, а не в приговор.
#[test]
fn template_call_non_literal_marks_owner() {
    let r = extract_extra_usages(
        "Макет = ПолучитьМакет(ИмяМакета);",
        Some("Report.РегламентированныйОтчёт"),
    );
    let m = r
        .iter()
        .find(|u| u.usage_kind == "template_call_non_literal")
        .unwrap_or_else(|| panic!("маркер не найден: {r:?}"));
    assert_eq!(m.object_ref, "Report.РегламентированныйОтчёт");
    assert_eq!(m.object_ref_key, "report.регламентированныйотчёт");
    assert!(m.member_path.is_none(), "имя макета неизвестно: {m:?}");

    // Без владельца приписать некому — маркера нет.
    assert!(
        extract_extra_usages("Макет = ПолучитьМакет(ИмяМакета);", None)
            .iter()
            .all(|u| u.usage_kind != "template_call_non_literal")
    );

    // Общий макет: корзина вычисляемых ссылок — про макеты владельца, тут его нет.
    assert!(
        extract_extra_usages("Макет = ПолучитьОбщийМакет(ИмяМакета);", Some("Report.X")).is_empty()
    );

    // Менеджер-приёмник даёт владельца даже без пути модуля.
    let r = extract_extra_usages("Макет = Справочники.ВидыНалогов.ПолучитьМакет(Имя);", None);
    let m = r
        .iter()
        .find(|u| u.usage_kind == "template_call_non_literal")
        .unwrap_or_else(|| panic!("маркер не найден: {r:?}"));
    assert_eq!(m.object_ref, "Catalog.ВидыНалогов");
}

/// Склейка, второй аргумент и литерал не-идентификатор — та же неясная цель.
#[test]
fn template_call_non_literal_covers_concat_and_bad_literal() {
    for src in [
        "Макет = ПолучитьМакет(\"Форма\" + Номер);",
        "Макет = ПолучитьМакет(\"Форма\", Номер);",
        "Макет = ПолучитьМакет(\"Форма.СПодстановкой\");",
    ] {
        let r = extract_extra_usages(src, Some("Report.X"));
        assert!(
            r.iter()
                .any(|u| u.usage_kind == "template_call_non_literal"),
            "{src}: {r:?}"
        );
    }
}

/// Приёмник-выражение (`ПолучитьМакетОбъекта(Ссылка).ПолучитьМакет("X")`):
/// владельца из приёмника не вывести, но при известном пути модуля макет
/// приписывается владельцу модуля — как делал канал 1.10.0. Вид сохраняется,
/// чтобы число таких мест оставалось видно счётчиком.
#[test]
fn template_call_via_receiver_resolves_owner_when_known() {
    let src = "Схема = ОбщегоНазначения.ПолучитьМакетОбъекта(Ссылка).ПолучитьМакет(\"ПФ\");";
    let r = extract_extra_usages(src, Some("Report.РегламентированныйОтчёт"));
    let tpl = r
        .iter()
        .find(|u| u.usage_kind.starts_with("template"))
        .unwrap_or_else(|| panic!("вызов макета не найден: {r:?}"));
    assert_eq!(tpl.object_ref, "Report.РегламентированныйОтчёт.Template.ПФ");
    assert_eq!(tpl.usage_kind, "template_call_via_receiver");

    // Без владельца модуля та же строка остаётся парой-счётчиком.
    let r = extract_extra_usages(src, None);
    let tpl = r
        .iter()
        .find(|u| u.usage_kind.starts_with("template"))
        .unwrap_or_else(|| panic!("вызов макета не найден: {r:?}"));
    assert_eq!(tpl.object_ref, "Template");
    assert_eq!(tpl.usage_kind, "template_call_via_receiver");
}

// ── common_module_via_literal (F1b: строковый доступ к общему модулю) ─────

#[test]
fn common_module_literal_in_code_is_usage() {
    let r = extra_kinds("МодульСобытия = ОбщийМодуль(\"ОбменДаннымиСобытия\");");
    assert_eq!(
        r,
        vec![(
            "CommonModule.ОбменДаннымиСобытия".to_string(),
            None,
            "common_module_via_literal"
        )]
    );
}

#[test]
fn common_module_literal_en_form_and_inner_spaces() {
    let r = extra_kinds("M = CommonModule( \"CommonModuleName\" );");
    assert_eq!(
        r,
        vec![(
            "CommonModule.CommonModuleName".to_string(),
            None,
            "common_module_via_literal"
        )]
    );
}

/// Непокрытые формы не извлекаются вовсе: имя не литерал, склейка, второй
/// аргумент, имя с пробелом, часть длинного
/// идентификатора (`ОбщегоНазначенияОбщийМодуль(…)` — обёртка БСП).
#[test]
fn common_module_literal_ignored_outside_real_code_or_without_single_literal() {
    assert!(extra_kinds("Модуль = ОбщийМодуль(Имя);").is_empty());
    assert!(extra_kinds("Модуль = ОбщийМодуль(\"Обмен\" + Суффикс);").is_empty());
    assert!(extra_kinds("Модуль = ОбщийМодуль(\"Обмен\", Параметр);").is_empty());
    assert!(extra_kinds("Модуль = ОбщийМодуль(\"Обмен Данными\");").is_empty());
    assert!(extra_kinds("Модуль = ОбщийМодуль(\"\");").is_empty());
    assert!(extra_kinds("Модуль = ОбщегоНазначенияОбщийМодуль(\"Обмен\");").is_empty());
    assert!(extra_kinds("// ОбщийМодуль(\"Обмен\")").is_empty());
    assert!(extra_kinds("С = \"ОбщийМодуль(\"\"Обмен\"\")\";").is_empty());
}

/// #149: запись БСП с модулем слева и менеджер объекта во множественном числе.
/// Единственное число находит базовый разбор — вторая строка не появляется.
#[test]
fn common_module_literal_through_module_and_manager() {
    for (code, expected) in [
        (
            "М = ОбщегоНазначения.ОбщийМодуль(\"Цель\");",
            ("CommonModule.Цель", "common_module_via_literal"),
        ),
        (
            "M = Common.CommonModule(\"Target\");",
            ("CommonModule.Target", "common_module_via_literal"),
        ),
        (
            "М = ОбщегоНазначения.ОбщийМодуль(\"РегистрыСведений.Цены\");",
            ("InformationRegister.Цены", "full_name_via_literal"),
        ),
        (
            "М = ОбщийМодуль(\"Справочники.Организации\");",
            ("Catalog.Организации", "full_name_via_literal"),
        ),
        (
            "М = ОбщегоНазначения.ОбщийМодуль(\"РегистрСведений.Цены\");",
            ("InformationRegister.Цены", "full_name_via_literal"),
        ),
    ] {
        let found = extract_code_usages_for_index(code, None);
        let got: Vec<_> = found
            .iter()
            .map(|u| (u.object_ref.as_str(), u.usage_kind))
            .collect();
        assert_eq!(got, [expected], "{code}");
    }
    for code in [
        "М = ОбщегоНазначения.ОбщийМодуль(\"Неизвестное.Имя\");",
        "М = ОбщегоНазначения.ОбщийМодуль(\"Справочники.Имя.Лишнее\");",
        "М = ОбщегоНазначения.ОбщийМодуль(\"Справочники.\");",
        "М = ОбщегоНазначения.ОбщийМодуль(\"Цель\" + Суффикс);",
    ] {
        let found = extract_code_usages_for_index(code, None);
        assert!(found.is_empty(), "{code}: {found:?}");
    }
}

/// Соседние извлечения на той же строке не ломаются (маркер литерала).
#[test]
fn common_module_literal_does_not_break_neighbour_usages() {
    // Весь набор индексатора: `manager` приходит из базового разбора,
    // наш строковый канал — из дополнительных.
    let r = extract_code_usages_for_index(
        "Схема = ПолучитьМакет(\"Макет1\"); М = ОбщийМодуль(\"Обмен\"); Д = Документы.Заказ;",
        None,
    );
    let got: Vec<(&str, &str)> = r
        .iter()
        .map(|u| (u.object_ref.as_str(), u.usage_kind))
        .collect();
    assert!(
        got.contains(&("CommonModule.Обмен", "common_module_via_literal")),
        "{r:?}"
    );
    assert!(
        r.iter()
            .any(|u| u.usage_kind == "template_call" && u.member_path.as_deref() == Some("Макет1")),
        "{r:?}"
    );
    assert!(got.contains(&("Document.Заказ", "manager")), "{r:?}");
}

// ── common_picture / style_item (D1: ссылки на картинки и элементы стиля) ──

#[test]
fn picture_library_in_code_is_common_picture() {
    // RU-форма обращения к общей библиотеке картинок (реальный синтаксис).
    let r = extra_kinds("Картинка = БиблиотекаКартинок.Комментарий;");
    assert_eq!(
        r,
        vec![(
            "CommonPicture.Комментарий".to_string(),
            None,
            "common_picture"
        )]
    );
    // EN-форма свойства глобального контекста.
    let r = extra_kinds("Pic = PictureLibrary.Answer;");
    assert_eq!(
        r,
        vec![("CommonPicture.Answer".to_string(), None, "common_picture")]
    );
    // Форма метаданного (в XML встречается как CommonPicture.X).
    let r = extra_kinds("P = CommonPicture.Информация32;");
    assert_eq!(
        r,
        vec![(
            "CommonPicture.Информация32".to_string(),
            None,
            "common_picture"
        )]
    );
}

#[test]
fn style_collection_in_code_is_style_item() {
    let r = extra_kinds("Цвет = ЦветаСтиля.ПросроченныеДанныеЦвет;");
    assert_eq!(
        r,
        vec![(
            "StyleItem.ПросроченныеДанныеЦвет".to_string(),
            None,
            "style_item"
        )]
    );
    let r = extra_kinds("Ш = ШрифтыСтиля.КрупныйШрифтТекста;");
    assert_eq!(
        r,
        vec![(
            "StyleItem.КрупныйШрифтТекста".to_string(),
            None,
            "style_item"
        )]
    );
    let r = extra_kinds("C = StyleColors.AccentColor;");
    assert_eq!(
        r,
        vec![("StyleItem.AccentColor".to_string(), None, "style_item")]
    );
}

#[test]
fn picture_and_style_ignored_in_strings_and_comments() {
    // В строке/комментарии это текст, а не обращение.
    assert!(extra_kinds("С = \"БиблиотекаКартинок.Папка\";").is_empty());
    assert!(extra_kinds("// ЦветаСтиля.ЦветФонаФормы").is_empty());
}

/// E4: метод коллекции и доступ к полю НЕ являются ссылками на объекты
/// метаданных (ложный класс «метод библиотеки / доступ к полю»).
#[test]
fn picture_library_method_and_field_access_are_not_usages() {
    // (а) метод коллекции: `БиблиотекаКартинок.Есть(Имя)` — метод, а не
    // обращение к объекту `CommonPicture.Есть`.
    assert!(
        extra_kinds("Если БиблиотекаКартинок.Есть(Имя) Тогда").is_empty(),
        "метод библиотеки картинок не должен давать common_picture"
    );
    // (б) доступ к полю объекта: `<Объект>.БиблиотекаКартинок.Комментарий`.
    assert!(
        extra_kinds("К = МойОбъект.БиблиотекаКартинок.Комментарий;").is_empty(),
        "поле объекта не должно давать common_picture"
    );
    // То же правило для элементов стиля.
    assert!(extra_kinds("Ц = МойОбъект.ЦветаСтиля.ЦветФона;").is_empty());
    assert!(extra_kinds("Ш = МойОбъект.ШрифтыСтиля.Шрифт;").is_empty());
    assert!(extra_kinds("Р = МойОбъект.РамкиСтиля.Рамка;").is_empty());
    // Настоящее обращение (без метода/поля) остаётся видимым.
    let r = extra_kinds("К = БиблиотекаКартинок.Комментарий;");
    assert_eq!(
        r,
        vec![(
            "CommonPicture.Комментарий".to_string(),
            None,
            "common_picture"
        )]
    );
    // И обычная ссылка на элемент стиля тоже.
    let r = extra_kinds("Ц = ЦветаСтиля.ПросроченныеДанныеЦвет;");
    assert_eq!(
        r,
        vec![(
            "StyleItem.ПросроченныеДанныеЦвет".to_string(),
            None,
            "style_item"
        )]
    );
}

#[test]
fn xml_usages_extract_picture_and_style_forms() {
    let xml = r#"<Form>
  <Picture><xr:Ref>CommonPicture.Напоминание</xr:Ref></Picture>
  <TextColor>style:ПросроченныеДанныеЦвет</TextColor>
  <dcscor:value xsi:type="v8ui:Color">style:НедоступныеДанныеЦвет</dcscor:value>
</Form>"#;
    let r = extract_xml_usages(xml);
    let got: Vec<(String, &str, usize)> = r
        .iter()
        .map(|u| (u.object_ref.clone(), u.usage_kind, u.line))
        .collect();
    assert_eq!(
        got,
        vec![
            ("CommonPicture.Напоминание".to_string(), "common_picture", 2),
            (
                "StyleItem.ПросроченныеДанныеЦвет".to_string(),
                "style_item",
                3
            ),
            (
                "StyleItem.НедоступныеДанныеЦвет".to_string(),
                "style_item",
                4
            ),
        ],
        "{r:?}"
    );
    // Ключи в нижнем регистре — регистронезависимый поиск без UDF.
    assert_eq!(r[1].object_ref_key, "styleitem.просроченныеданныецвет");
}

#[test]
fn xml_usages_ignore_namespace_and_manifest_like_text() {
    // `xmlns:style="..."` — объявление пространства имён, не ссылка.
    let xml = r#"<MetaDataObject xmlns:style="http://v8.1c.ru/8.1/data/ui/style" xmlns:xsi="x" version="2.13"/>"#;
    assert!(
        extract_xml_usages(xml).is_empty(),
        "{:?}",
        extract_xml_usages(xml)
    );
    // Пустой идентификатор после маркера не даёт обращения.
    assert!(extract_xml_usages("<a>style:</a>").is_empty());
}

// ── #121: полные имена формы и предопределённого значения ──────────────

fn usage(
    object_ref: &str,
    member: Option<&str>,
    kind: &'static str,
) -> (String, Option<String>, &'static str) {
    (object_ref.to_string(), member.map(str::to_string), kind)
}

#[test]
fn form_full_name_in_call_argument_is_not_query() {
    // Реальные строки УТ: БизнесСетьКлиент, строка 195.
    assert_eq!(
        kinds(
            "\tОткрытьФорму(\"Обработка.БизнесСеть.Форма.ПоискДокументаПоQRКоду\", , ЭтотОбъект);"
        ),
        vec![usage(
            "DataProcessor.БизнесСеть",
            Some("Form.ПоискДокументаПоQRКоду"),
            "form_via_literal"
        )]
    );
    assert_eq!(
        kinds("Ф = ПолучитьФорму(\"Документ.ЗаказКлиента.Форма.ФормаДокумента\");"),
        vec![usage(
            "Document.ЗаказКлиента",
            Some("Form.ФормаДокумента"),
            "form_via_literal"
        )]
    );
    // Английские функции и сегмент `Form`.
    assert_eq!(
        kinds("OpenForm(\"Catalog.Items.Form.ItemForm\", Params);"),
        vec![usage(
            "Catalog.Items",
            Some("Form.ItemForm"),
            "form_via_literal"
        )]
    );
    assert_eq!(
        kinds("F = GetForm(\"Document.Order.ListForm\");"),
        vec![usage(
            "Document.Order",
            Some("ListForm"),
            "form_via_literal"
        )]
    );
    // Стандартная форма без сегмента `Форма` и объект без формы.
    assert_eq!(
        kinds("ОткрытьФорму(\"Справочник.Номенклатура.ФормаСписка\");"),
        vec![usage(
            "Catalog.Номенклатура",
            Some("ФормаСписка"),
            "form_via_literal"
        )]
    );
    assert_eq!(
        kinds("ОткрытьФорму(\"Отчет.Продажи\");"),
        vec![usage("Report.Продажи", None, "form_via_literal")]
    );
}

#[test]
fn predefined_value_full_name_in_call_argument_is_not_query() {
    // Реальная строка УТ: АнкетированиеКлиент, строка 213.
    assert_eq!(
        kinds(
            "\t\tЕсли Вопрос.ТипОтвета = ПредопределенноеЗначение(\"Перечисление.ТипыОтветовНаВопрос.ОдинВариантИз\") Тогда"
        ),
        vec![usage(
            "Enum.ТипыОтветовНаВопрос",
            Some("ОдинВариантИз"),
            "predefined_via_literal"
        )]
    );
    assert_eq!(
        kinds("X = PredefinedValue(\"Catalog.Currencies.EmptyRef\");"),
        vec![usage(
            "Catalog.Currencies",
            Some("EmptyRef"),
            "predefined_via_literal"
        )]
    );
}

#[test]
fn query_and_manager_keep_their_kind_next_to_literal_calls() {
    // ЗНАЧЕНИЕ внутри текста запроса остаётся `query`.
    assert_eq!(
        kinds(
            "Запрос.Текст = \"ГДЕ Т.Статус = ЗНАЧЕНИЕ(Перечисление.ТипыОтветовНаВопрос.ОдинВариантИз)\";"
        ),
        vec![usage(
            "Enum.ТипыОтветовНаВопрос",
            Some("ОдинВариантИз"),
            "query"
        )]
    );
    // Настоящий запрос к тому же объекту в одной строке с вызовом.
    assert_eq!(
        kinds(
            "ОткрытьФорму(\"Документ.ЗаказКлиента.Форма.ФормаДокумента\"); Т = \"ВЫБРАТЬ * ИЗ Документ.ЗаказКлиента\";"
        ),
        vec![
            usage(
                "Document.ЗаказКлиента",
                Some("Form.ФормаДокумента"),
                "form_via_literal"
            ),
            usage("Document.ЗаказКлиента", None, "query"),
        ]
    );
    // Обращение через менеджер сохраняет вид.
    assert_eq!(
        kinds("Ф = Документы.ЗаказКлиента.ПолучитьФорму(\"ФормаДокумента\");"),
        vec![usage("Document.ЗаказКлиента", None, "manager")]
    );
    // Склейка остаётся частью собираемого текста — прежний разбор.
    let src = "ОткрытьФорму(\"Документ.ЗаказКлиента.Форма.\" + Имя);";
    assert!(
        kinds(src).iter().all(|(_, _, kind)| *kind == "query"),
        "{src}: {:?}",
        kinds(src)
    );
    // #129: отдельное полное имя формы вне вызова (переменная, метод чужого
    // объекта) — форма; прочее отдельное имя — общий строковый вид.
    for src in [
        "Имя = \"Документ.ЗаказКлиента.Форма.ФормаДокумента\"; ОткрытьФорму(Имя);",
        "Объект.ОткрытьФорму(\"Документ.ЗаказКлиента.Форма.ФормаДокумента\");",
    ] {
        assert_eq!(
            kinds(src),
            vec![usage(
                "Document.ЗаказКлиента",
                Some("Form.ФормаДокумента"),
                "form_via_literal"
            )],
            "{src}"
        );
    }
    assert_eq!(
        kinds("Сообщить(\"Перечисление.ТипыОтветовНаВопрос.ОдинВариантИз\");"),
        vec![usage(
            "Enum.ТипыОтветовНаВопрос",
            Some("ОдинВариантИз"),
            "full_name_via_literal"
        )]
    );
    // Неразобранный аргумент вызова — отдельное полное имя: точка маршрута,
    // лишний сегмент формы.
    assert_eq!(
        kinds("X = ПредопределенноеЗначение(\"БизнесПроцесс.Задание.ТочкаМаршрута.Старт\");"),
        vec![usage(
            "BusinessProcess.Задание",
            Some("ТочкаМаршрута"),
            "full_name_via_literal"
        )]
    );
    assert_eq!(
        kinds("ОткрытьФорму(\"Документ.ЗаказКлиента.Форма.ФормаДокумента.Лишний\");"),
        vec![usage(
            "Document.ЗаказКлиента",
            Some("Форма"),
            "full_name_via_literal"
        )]
    );
    assert!(kinds("ОткрытьФорму(\"Неизвестно.X.Форма.Y\");").is_empty());
}

// ── #129: полные имена вне текста запроса ─────────────────────────────

#[test]
fn open_form_with_argument_on_next_line_is_form() {
    // Аргумент ОткрытьФорму перенесён на новую строку.
    for (src, object, member) in [
        (
            "ОткрытьФорму(\n\t\"Отчет.ОтчетПример.ФормаОбъекта\",\n\tПараметры);",
            "Report.ОтчетПример",
            "ФормаОбъекта",
        ),
        (
            "OpenForm(\n    \"Catalog.Goods.ChoiceForm\", Params);",
            "Catalog.Goods",
            "ChoiceForm",
        ),
        (
            "ОткрытьФорму(\n\n\t\"Справочник.Товары.Форма.ФормаЭлемента\")",
            "Catalog.Товары",
            "Form.ФормаЭлемента",
        ),
    ] {
        assert_eq!(
            kinds(src),
            vec![usage(object, Some(member), "form_via_literal")],
            "{src}"
        );
    }
    // Предопределённое значение с аргументом на новой строке.
    assert_eq!(
        kinds("X = PredefinedValue(\n\"Catalog.Currencies.EmptyRef\");"),
        vec![usage(
            "Catalog.Currencies",
            Some("EmptyRef"),
            "predefined_via_literal"
        )]
    );
}

#[test]
fn form_full_names_in_assignment_and_comparison_are_forms() {
    for (src, member) in [
        (
            "ИмяФормы = \"Справочник.Товары.ФормаВыбора\";",
            "ФормаВыбора",
        ),
        ("FormName = \"Catalog.Goods.ChoiceForm\";", "ChoiceForm"),
        ("FormName = \"Catalog.Goods.ListForm\";", "ListForm"),
        ("FormName = \"Catalog.Goods.ObjectForm\";", "ObjectForm"),
        (
            "Если Форма.ИмяФормы = \"Справочник.Товары.Форма.ФормаЭлемента\" Тогда",
            "Form.ФормаЭлемента",
        ),
        (
            "If ThisForm.FormName = \"Catalog.Goods.Form.ItemForm\" Then",
            "Form.ItemForm",
        ),
    ] {
        let got = kinds(src);
        assert_eq!(got.len(), 1, "{src}: {got:?}");
        assert_eq!(got[0].1.as_deref(), Some(member), "{src}");
        assert_eq!(got[0].2, "form_via_literal", "{src}");
    }
}

#[test]
fn data_lock_add_is_lock_array_add_is_not() {
    let src = "Процедура Записать()\n\
                   \tБлокировка = Новый БлокировкаДанных;\n\
                   \tЭлемент = Блокировка.Добавить(\"РегистрСведений.Цены\");\n\
                   \tМассив = Новый Массив;\n\
                   \tМассив.Добавить(\"Документ.ЗаказКлиента\");\n\
                   КонецПроцедуры";
    assert_eq!(
        kinds(src),
        vec![
            usage("InformationRegister.Цены", None, "data_lock_via_literal"),
            usage("Document.ЗаказКлиента", None, "full_name_via_literal"),
        ]
    );
    // Английский вариант, аргумент на новой строке.
    let src = "Procedure Lock()\n\
                   \tDataLock = New DataLock;\n\
                   \tItem = DataLock.Add(\n\
                   \t\t\"InformationRegister.Prices\");\n\
                   EndProcedure";
    assert_eq!(
        kinds(src),
        vec![usage(
            "InformationRegister.Prices",
            None,
            "data_lock_via_literal"
        )]
    );
}

#[test]
fn data_lock_scope_ends_with_procedure_and_reassignment() {
    // Переменная блокировки другой процедуры — не блокировка.
    let src = "Процедура А()\n\
                   \tБлокировка = Новый БлокировкаДанных;\n\
                   КонецПроцедуры\n\
                   Процедура Б()\n\
                   \tБлокировка.Добавить(\"РегистрСведений.Цены\");\n\
                   КонецПроцедуры";
    assert_eq!(
        kinds(src),
        vec![usage(
            "InformationRegister.Цены",
            None,
            "full_name_via_literal"
        )]
    );
    // Переприсвоенная переменная — тоже.
    let src = "Блокировка = Новый БлокировкаДанных;\n\
                   Блокировка = Новый Массив;\n\
                   Блокировка.Добавить(\"РегистрСведений.Цены\");";
    assert_eq!(
        kinds(src),
        vec![usage(
            "InformationRegister.Цены",
            None,
            "full_name_via_literal"
        )]
    );
    // Метод с тем же именем на цепочке — не голая переменная.
    let src = "Блокировка = Новый БлокировкаДанных;\n\
                   Объект.Блокировка.Добавить(\"РегистрСведений.Цены\");";
    assert_eq!(
        kinds(src),
        vec![usage(
            "InformationRegister.Цены",
            None,
            "full_name_via_literal"
        )]
    );
}

#[test]
fn query_texts_keep_query_kind() {
    // Однострочный запрос, многострочный запрос с отдельной строкой пути и
    // путь, склеенный с текстом запроса.
    for (src, object) in [
        ("Т = \"SELECT * FROM Catalog.Goods\";", "Catalog.Goods"),
        (
            "Запрос.Текст = \"ВЫБРАТЬ\n\t|\tТ.Ссылка\n\t|ИЗ\n\t|\tСправочник.Товары\n\t|\tКАК Т\";",
            "Catalog.Товары",
        ),
        (
            "Запрос.Текст = \"ВЫБРАТЬ\n\t|Справочник.Товары\n\t|\";",
            "Catalog.Товары",
        ),
        (
            "Т = \"SELECT * FROM \" + \"Catalog.Goods\";",
            "Catalog.Goods",
        ),
        ("Т = \"Справочник.Товары\" + Условие;", "Catalog.Товары"),
        (
            "Т = \"ВЫБРАТЬ * ИЗ \" +\n\t\"Справочник.Товары\";",
            "Catalog.Товары",
        ),
    ] {
        assert_eq!(kinds(src), vec![usage(object, None, "query")], "{src}");
    }
}

#[test]
fn other_standalone_names_get_general_literal_kind() {
    assert_eq!(
        kinds("МД = Метаданные.НайтиПоПолномуИмени(\"Справочник.Товары\");"),
        vec![usage("Catalog.Товары", None, "full_name_via_literal")]
    );
    // Тип-ссылка сохраняет свой вид.
    assert_eq!(
        kinds("Т = Тип(\"СправочникСсылка.Товары\");"),
        vec![usage("Catalog.Товары", None, "ref_type")]
    );
    // Неизвестный тип ничего не даёт.
    assert!(kinds("Х = \"Неизвестно.Товары\";").is_empty());
}

#[test]
fn common_module_call_split_between_lines() {
    let found = |code: &str| -> Vec<(String, &'static str, usize)> {
        extract_extra_usages(code, None)
            .into_iter()
            .map(|u| (u.object_ref, u.usage_kind, u.line))
            .collect()
    };
    let module = |line| {
        (
            "CommonModule.Цель".to_string(),
            "common_module_via_literal",
            line,
        )
    };
    for (code, line) in [
        ("М = ОбщегоНазначения.ОбщийМодуль(\n\t\"Цель\");", 2),
        (
            "М = ОбщийМодуль( // имя ниже\r\n\r\n\t// вот\r\n\t\"Цель\"\r\n);",
            4,
        ),
        ("М = ОбщийМодуль(\"Цель\"\n);", 1),
    ] {
        assert_eq!(found(code), [module(line)], "{code}");
    }
    assert_eq!(
        found("М = ОбщийМодуль(\n\"РегистрыСведений.Цены\"); Д = ОбщийМодуль(\"Цель\");"),
        [
            (
                "InformationRegister.Цены".to_string(),
                "full_name_via_literal",
                2
            ),
            module(2)
        ]
    );
    for code in [
        "М = ОбщийМодуль(\n\"Цель\" + Имя);",
        "М = ОбщийМодуль(\n\"Цель\"\n+ Имя);",
        "М = ОбщийМодуль(\n\"Цель\", Имя);",
        "М = ОбщийМодуль(\nИмя, \"Цель\");",
        "М = ОбщийМодуль(\n\"Не имя\");",
    ] {
        assert_eq!(found(code), [], "{code}");
    }
}

#[test]
fn links_and_xdto_types_are_not_queries() {
    let whole = "full_name_via_literal";
    for (literal, kind) in [
        ("e1cib/list/Справочник.Товары", whole),
        ("E1CIB/command/Справочник.Товары.Команда.Список", whole),
        (
            "{http://v8.1c.ru/edi/EnterpriseData/1.8}Справочник.Товары",
            whole,
        ),
        ("Справочник.Товары", whole),
        ("Справочник.Товары.", "query"),
        ("ВЫБРАТЬ Т.Ссылка ИЗ Справочник.Товары КАК Т", "query"),
        ("{ВЫБРАТЬ Т.Ссылка} ИЗ Справочник.Товары КАК Т", "query"),
    ] {
        let found: Vec<_> = extract_code_usages(&format!("А = \"{literal}\";"))
            .into_iter()
            .map(|u| (u.object_ref, u.usage_kind))
            .collect();
        assert_eq!(found, [("Catalog.Товары".to_string(), kind)], "{literal}");
    }
}
