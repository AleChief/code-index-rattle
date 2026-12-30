//! `posting_map` на срезе настоящей конфигурации из тестов оригинала: записи движений в
//! общем модуле и в модуле менеджера, чтение вместо записи, запись по чужому регистру,
//! упоминание без записи и объявленный регистр вовсе без кода.

mod support;

use ci_bsl_tools::execute;
use ci_json::Json;
use ci_tools::Limits;
use support::Loader;

const REG_ACC: &str = "AccumulationRegister.РегНакопления";
const REG_ACC_OTHER: &str = "AccumulationRegister.ЧужойРегистр";
const REG_ACC_SILENT: &str = "AccumulationRegister.РегБезКода";
const REG_BUH: &str = "AccountingRegister.РегБухгалтерии";
const OBJ_MODULE: &str = "base/Documents/ТестовыйДокумент/Ext/ObjectModule.bsl";
const MGR_MODULE: &str = "base/Documents/ТестовыйДокумент/Ext/ManagerModule.bsl";
const COM_MODULE: &str = "base/CommonModules/УчетТоваров/Ext/Module.bsl";
const FORM_MODULE: &str = "base/Documents/ТестовыйДокумент/Forms/Форма/Ext/Form/Module.bsl";
const OVERRIDABLE: &str = "base/CommonModules/PostingOverridable/Ext/Module.bsl";

/// Чем срез отличается от основного.
struct Case<'a> {
    /// Имя обработчика проведения, пустое — процедуры нет.
    handler: &'a str,
    /// Тело `СформироватьДвижения`.
    body: &'a str,
    /// Имя процедуры модуля менеджера в таблице функций.
    manager: &'a str,
    /// Вызовы на английском варианте языка.
    is_english: bool,
    /// Вызовы и обращения записаны прописными.
    is_upper: bool,
}

const BASE: Case = Case {
    handler: "ОбработкаПроведения",
    body: "",
    manager: "СформироватьПроводки",
    is_english: false,
    is_upper: false,
};

fn fixture(case: &Case) -> Loader {
    let mut loader = Loader::default();
    let files = format!(
        r#"[[1,"{OBJ_MODULE}","bsl"],[2,"{MGR_MODULE}","bsl"],[3,"{COM_MODULE}","bsl"],
            [4,"{FORM_MODULE}","bsl"],[5,"{OVERRIDABLE}","bsl"]]"#
    );
    loader.rows("files", "id path language", &files);
    let functions = "file_id name line_start line_end body";
    if !case.handler.is_empty() {
        loader.rows(
            "functions",
            functions,
            &format!(r#"[[1,"{}",10,30,""]]"#, case.handler),
        );
    }
    let body = Json::text(case.body).to_text();
    let rows = format!(
        r#"[[3,"СформироватьДвижения",20,40,{body}],[2,"{}",5,15,""],[4,"ПриЗаписи",1,10,""],
            [2,"НиктоНеВызывает",50,60,""]]"#,
        case.manager
    );
    loader.rows("functions", functions, &rows);
    let handler = if case.handler.is_empty() {
        BASE.handler
    } else {
        case.handler
    };
    let edges = format!(
        r#"[["{OBJ_MODULE}::{handler}","СформироватьДвижения","{COM_MODULE}::СформироватьДвижения","direct"],
            ["{OBJ_MODULE}::{handler}","СформироватьПроводки","{MGR_MODULE}::СформироватьПроводки","direct"]]"#
    );
    loader.rows(
        "proc_call_graph",
        "caller_proc_key callee_proc_name callee_proc_key call_type",
        &edges,
    );
    let mut calls = r#"[
        [3,"Движения.РегНакопления.Добавить",25,"СформироватьДвижения"],
        [3,"Движения.РегНакопления.Найти",27,"СформироватьДвижения"],
        [3,"Движения.ЧужойРегистр.Добавить",26,"СформироватьДвижения"],
        [3,"Движения.Записать",28,"СформироватьДвижения"],
        [2,"Движения.Добавить",14,"СформироватьПроводки"],
        [2,"Движения.РегБухгалтерии.Добавить",12,"СформироватьПроводки"],
        [2,"Движения.РегБухгалтерии.ДополнительныеСвойства.Вставить",13,"СформироватьПроводки"],
        [4,"Движения.РегНакопления.Добавить",6,"ПриЗаписи"],
        [5,"Движения.РегНакопления.Добавить",3,"OnPosting"]]"#
        .to_string();
    if case.is_english {
        calls = calls.replace("Движения.", "RegisterRecords.");
        calls = calls
            .replace(".Добавить", ".Add")
            .replace(".Записать", ".Write");
    }
    if case.is_upper {
        let mut rows = Vec::new();
        for row in Json::parse(&calls).unwrap().as_array().unwrap() {
            let mut cells = row.as_array().unwrap().to_vec();
            cells[1] = Json::String(cells[1].as_str().unwrap().to_uppercase());
            rows.push(Json::Array(cells));
        }
        calls = Json::Array(rows).to_text();
    }
    loader.rows("calls", "file_id callee line caller", &calls);
    let links = format!(
        r#"[["Document.ТестовыйДокумент","{REG_ACC}","{}","recorder"],
            ["Document.ТестовыйДокумент","{REG_BUH}","{}","recorder"],
            ["Document.ТестовыйДокумент","{REG_ACC_SILENT}","{}","recorder"]]"#,
        REG_ACC.to_lowercase(),
        REG_BUH.to_lowercase(),
        REG_ACC_SILENT.to_lowercase()
    );
    loader.rows(
        "data_links",
        "from_object to_object to_object_key link_kind",
        &links,
    );
    for (register, path, line) in [
        (REG_ACC, COM_MODULE, 25),
        (REG_BUH, MGR_MODULE, 12),
        (REG_ACC_OTHER, COM_MODULE, 26),
    ] {
        let written = match (case.is_upper, register.split_once('.')) {
            (true, Some((kind, name))) => format!("{kind}.{}", name.to_uppercase()),
            _ => register.to_string(),
        };
        let row = format!(
            r#"[["{written}","{}","manager","{path}",{line}]]"#,
            register.to_lowercase()
        );
        loader.rows(
            "metadata_code_usages",
            "object_ref object_ref_key usage_kind file_path line",
            &row,
        );
    }
    for (kind, path) in [("ObjectModule", OBJ_MODULE), ("ManagerModule", MGR_MODULE)] {
        let object = "Documents.ТестовыйДокумент";
        let row = format!(r#"[["{object}.{kind}","{object}","{kind}","{path}"]]"#);
        loader.rows(
            "metadata_modules",
            "full_name object_name module_type code_path",
            &row,
        );
    }
    loader
}

/// Ответ инструмента: поле `result`.
fn ask(loader: Loader, args: &str) -> Json {
    let tables = loader.finish("");
    let args = args
        .replacen('{', r#"{"object":"Document.ТестовыйДокумент","#, 1)
        .replace(",}", "}");
    let answer = execute(
        &tables.repo(),
        "posting_map",
        &Json::parse(&args).unwrap(),
        &Limits::standard(),
    )
    .unwrap();
    answer.get("result").unwrap().clone()
}

fn at<'a>(value: &'a Json, path: &str) -> &'a Json {
    let mut value = value;
    for key in path.split('.') {
        value = value
            .get(key)
            .unwrap_or_else(|| panic!("нет {key} в {}", value.to_text()));
    }
    value
}

/// Записи строками «регистр|член|процедура|файл|строка».
fn writes(result: &Json) -> Vec<String> {
    let mut out = Vec::new();
    for row in at(result, "writes.rows").as_array().unwrap() {
        out.push(format!(
            "{}|{}|{}|{}|{}",
            row.get("register")
                .and_then(|name| name.as_str())
                .unwrap_or("-"),
            at(row, "member").as_str().unwrap(),
            at(row, "procedure").as_str().unwrap(),
            at(row, "file").as_str().unwrap(),
            at(row, "line").as_i64().unwrap(),
        ));
    }
    out
}

fn strings(value: &Json) -> Vec<&str> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item.as_str().unwrap())
        .collect()
}

#[test]
fn writes_name_the_register_the_procedure_and_the_line() {
    let result = ask(fixture(&BASE), "{}");
    assert_eq!(at(&result, "scope").as_str(), Some("call_graph"));
    let mut found = writes(&result);
    found.sort();
    // Нет чтения (`Найти`), чужого регистра, свойства набора и модуля формы; запись всего
    // набора и добавление по имени видны там, где пишутся регистры документа.
    let mut expected = vec![
        format!("{REG_ACC}|Добавить|СформироватьДвижения|{COM_MODULE}|25"),
        format!("{REG_BUH}|Добавить|СформироватьПроводки|{MGR_MODULE}|12"),
        format!("-|Записать|СформироватьДвижения|{COM_MODULE}|28"),
        format!("-|Добавить|СформироватьПроводки|{MGR_MODULE}|14"),
    ];
    expected.sort();
    assert_eq!(found, expected);
    assert_eq!(
        strings(at(&result, "registers_without_code")),
        [REG_ACC_SILENT]
    );
    assert!(strings(at(&result, "warnings")).is_empty());
}

/// Записи и упоминания, записанные в коде другим регистром, — те же (#234).
#[test]
fn writes_and_mentions_ignore_case() {
    let upper = Case {
        is_upper: true,
        ..BASE
    };
    let args = r#"{"include_manager_module":true}"#;
    let (usual, upper) = (ask(fixture(&BASE), args), ask(fixture(&upper), args));
    let fold = |result: &Json| {
        let mut rows = writes(result);
        for row in rows.iter_mut() {
            *row = row
                .replace("ДОБАВИТЬ", "Добавить")
                .replace("ЗАПИСАТЬ", "Записать");
        }
        rows
    };
    assert_eq!(fold(&usual).len(), 4);
    assert_eq!(fold(&upper), fold(&usual));
    assert_eq!(at(&upper, "mentions"), at(&usual, "mentions"));
}

/// Обработчик, записанный другим регистром, — та же точка входа (#234).
#[test]
fn posting_handler_in_any_case_is_the_entry_point() {
    let handler = "ОБРАБОТКАПРОВЕДЕНИЯ";
    let result = ask(fixture(&Case { handler, ..BASE }), "{}");
    let entry = format!("{OBJ_MODULE}::{handler}");
    assert_eq!(at(&result, "entry_point").as_str(), Some(entry.as_str()));
    assert!(strings(at(&result, "warnings")).is_empty());
}

#[test]
fn mentions_leave_out_the_manager_module_unless_asked() {
    for (args, has_manager) in [("{}", false), (r#"{"include_manager_module":true}"#, true)] {
        let result = ask(fixture(&BASE), args);
        let rows = at(&result, "mentions.rows").as_array().unwrap();
        let has = |path: &str| {
            rows.iter()
                .any(|row| at(row, "file").as_str() == Some(path))
        };
        assert!(has(COM_MODULE));
        assert_eq!(has(MGR_MODULE), has_manager);
    }
}

#[test]
fn mentions_beyond_the_row_limit_still_count_as_code() {
    let result = ask(
        fixture(&BASE),
        r#"{"include_manager_module":true,"limit":1}"#,
    );
    assert_eq!(at(&result, "mentions.truncated").as_bool(), Some(true));
    assert_eq!(at(&result, "mentions.rows").as_array().unwrap().len(), 1);
    assert_eq!(
        strings(at(&result, "registers_without_code")),
        [REG_ACC_SILENT]
    );
}

/// Набор готовит флаг, а заполняет общий механизм по имени. Закомментированный флаг, флаг
/// чужого регистра и `Ложь` записью не считаются.
#[test]
fn write_flag_in_the_body_is_a_write() {
    let body = "Процедура СформироватьДвижения()\r\n\
                \tДвижения.РегБезКода.Записывать = Истина;\r\n\
                \t// Движения.РегНакопления.Записывать = Истина;\r\n\
                \tДвижения.ЧужойРегистр.Записывать = Истина;\r\n\
                \tДвижения.РегНакопления.Записывать = Ложь;\r\n\
                \tregisterrecords.РегБухгалтерии.WRITE=true;\r\n\
                КонецПроцедуры";
    let result = ask(fixture(&Case { body, ..BASE }), "{}");
    let mut flags = writes(&result);
    flags.retain(|row| row.contains('='));
    assert_eq!(
        flags,
        [
            format!("{REG_BUH}|Write = True|СформироватьДвижения|{COM_MODULE}|25"),
            format!("{REG_ACC_SILENT}|Записывать = Истина|СформироватьДвижения|{COM_MODULE}|21"),
        ]
    );
    // Без точки входа флаг тоже виден.
    let result = ask(
        fixture(&Case {
            body,
            handler: "",
            ..BASE
        }),
        "{}",
    );
    assert_eq!(at(&result, "scope").as_str(), Some("heuristic"));
    assert!(
        writes(&result)
            .iter()
            .any(|row| row.starts_with(REG_ACC_SILENT))
    );
}

/// Место записи уже названо вызовом — второй строки флаг не даёт.
#[test]
fn write_flag_next_to_a_direct_write_adds_no_row() {
    let body = "Процедура СформироватьДвижения()\r\n\
                \tДвижения.РегНакопления.Записывать = Истина;\r\n\
                \tДВИЖЕНИЯ.РЕГБЕЗКОДА.ЗАПИСЫВАТЬ = ИСТИНА;\r\n\
                КонецПроцедуры";
    let rows = writes(&ask(fixture(&Case { body, ..BASE }), "{}"));
    let of = |register: &str| {
        rows.iter()
            .filter(|row| row.starts_with(register))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        of(REG_ACC),
        [&format!(
            "{REG_ACC}|Добавить|СформироватьДвижения|{COM_MODULE}|25"
        )]
    );
    let flag = format!("{REG_ACC_SILENT}|Записывать = Истина|СформироватьДвижения|{COM_MODULE}|22");
    assert_eq!(of(REG_ACC_SILENT), [&flag]);
}

#[test]
fn write_flag_needs_the_whole_literal() {
    for (line, is_write) in [
        ("Движения.РегБезКода.Записывать = Истина И Ложь;", false),
        (
            "RegisterRecords.РегБезКода.Write = True // the expression continues\n    And False;",
            false,
        ),
        ("Движения.РегБезКода.Записывать = Истина; // literal", true),
        (
            "RegisterRecords.РегБезКода.Write = True\nEndProcedure",
            true,
        ),
    ] {
        let rows = writes(&ask(fixture(&Case { body: line, ..BASE }), "{}"));
        assert_eq!(
            rows.iter().any(|row| row.starts_with(REG_ACC_SILENT)),
            is_write,
            "{line}"
        );
    }
}

#[test]
fn english_register_records_are_writes() {
    let english = Case {
        is_english: true,
        ..BASE
    };
    let rows = writes(&ask(fixture(&english), "{}"));
    assert!(rows.contains(&format!(
        "{REG_ACC}|Add|СформироватьДвижения|{COM_MODULE}|25"
    )));
    assert!(rows.contains(&format!("-|Write|СформироватьДвижения|{COM_MODULE}|28")));
    // Без точки входа модуль `…Overridable` отсекается, как и `…Переопределяемый`.
    let rows = writes(&ask(
        fixture(&Case {
            handler: "",
            ..english
        }),
        "{}",
    ));
    assert!(rows.iter().any(|row| row.starts_with(REG_ACC)));
    assert!(rows.iter().all(|row| !row.contains("Overridable")));
}

#[test]
fn movement_calls_are_recognised_by_their_last_name() {
    for (callee, shown) in [
        ("Движения.РегБезКода.Записать", Some("Записать")),
        ("Движения.РегБезКода.Загрузить", Some("Загрузить")),
        ("RegisterRecords.РегБезКода.Load", Some("Load")),
        ("registerrecords.РегБезКода.write", Some("write")),
        ("Движения.РегБезКода.Количество", None),
        ("RegisterRecords.РегБезКода.Find", None),
        ("Движения.Загрузить", None),
        ("Запрос.РегБезКода.Добавить", None),
    ] {
        let mut loader = fixture(&BASE);
        let row = format!(r#"[[3,"{callee}",33,"СформироватьДвижения"]]"#);
        loader.rows("calls", "file_id callee line caller", &row);
        let rows = writes(&ask(loader, "{}"));
        let found = rows.iter().find(|row| row.ends_with("|33"));
        let expected = shown.map(|member| {
            format!("{REG_ACC_SILENT}|{member}|СформироватьДвижения|{COM_MODULE}|33")
        });
        assert_eq!(found, expected.as_ref(), "{callee}");
    }
}

/// Обход доходит до файла через одну процедуру, а запись лежит в соседней, которую никто
/// не вызывает: строка остаётся с пометкой. Регистр букв в ключе графа может быть другим.
#[test]
fn write_in_an_unreached_procedure_is_marked() {
    let mut loader = fixture(&Case {
        manager: "СФОРМИРОВАТЬПРОВОДКИ",
        ..BASE
    });
    let row = r#"[[2,"Движения.РегБезКода.Добавить",55,"НиктоНеВызывает"]]"#;
    loader.rows("calls", "file_id callee line caller", row);
    let result = ask(loader, "{}");
    let rows = at(&result, "writes.rows").as_array().unwrap();
    let marked: Vec<&Json> = rows
        .iter()
        .filter(|row| {
            row.get("reached")
                .is_some_and(|flag| flag.as_bool() == Some(false))
        })
        .collect();
    assert_eq!(marked.len(), 1);
    assert_eq!(at(marked[0], "procedure").as_str(), Some("НиктоНеВызывает"));
    assert_eq!(at(marked[0], "register").as_str(), Some(REG_ACC_SILENT));
}

#[test]
fn english_posting_handler_is_the_entry_point() {
    let result = ask(
        fixture(&Case {
            handler: "pOsTiNg",
            ..BASE
        }),
        "{}",
    );
    let expected = format!("{OBJ_MODULE}::pOsTiNg");
    assert_eq!(at(&result, "entry_point").as_str(), Some(expected.as_str()));
}

/// Процедура с «Проведен» в имени точкой входа не становится: карта выглядела бы точной,
/// описывая пару файлов.
#[test]
fn missing_handler_gives_a_heuristic_map_with_a_hint() {
    let mut loader = fixture(&Case {
        handler: "",
        ..BASE
    });
    loader.rows(
        "functions",
        "file_id name line_start line_end",
        r#"[[2,"ПодготовитьПроведение",20,25]]"#,
    );
    let result = ask(loader, "{}");
    assert!(at(&result, "entry_point").is_null());
    assert_eq!(at(&result, "heuristic").as_bool(), Some(true));
    let warnings = strings(at(&result, "warnings"));
    let is_hint =
        |text: &&str| text.contains("ПодготовитьПроведение") && text.contains("не найден");
    assert!(warnings.iter().any(is_hint), "{warnings:?}");
}

const ROWS: usize = 205;

/// Документ с 205 записями.
fn long_document() -> Loader {
    let mut loader = fixture(&BASE);
    let mut calls = Vec::new();
    // Ещё четыре записи есть в самом срезе.
    for line in 0..ROWS - 4 {
        calls.push(format!(
            r#"[1,"Движения.РегНакопления.Добавить",{},"ОбработкаПроведения"]"#,
            line + 100
        ));
    }
    loader.rows(
        "calls",
        "file_id callee line caller",
        &format!("[{}]", calls.join(",")),
    );
    loader
}

#[test]
fn repeated_writes_of_a_procedure_are_one_row_with_a_count() {
    let result = ask(long_document(), "{}");
    let rows = at(&result, "writes.rows").as_array().unwrap();
    assert_eq!(rows.len(), 5);
    let row = rows
        .iter()
        .find(|row| at(row, "file").as_str() == Some(OBJ_MODULE))
        .unwrap();
    assert_eq!(at(row, "line").as_i64(), Some(100));
    assert_eq!(at(row, "hits").as_i64(), Some(ROWS as i64 - 4));
}

/// То же, но каждая запись в своей процедуре.
fn many_procedures() -> Loader {
    let mut loader = fixture(&BASE);
    let mut calls = Vec::new();
    for line in 0..ROWS - 4 {
        calls.push(format!(
            r#"[1,"Движения.РегНакопления.Добавить",{},"Проц{line:03}"]"#,
            line + 100
        ));
    }
    loader.rows(
        "calls",
        "file_id callee line caller",
        &format!("[{}]", calls.join(",")),
    );
    loader
}

#[test]
fn pages_of_writes_deliver_every_row_once() {
    let first = ask(
        many_procedures(),
        r#"{"writes_offset":0,"max_response_bytes":100000}"#,
    );
    assert_eq!(at(&first, "writes.count").as_i64(), Some(200));
    assert_eq!(at(&first, "writes.next_offset").as_i64(), Some(200));

    let mut delivered = Vec::new();
    let mut offset = 0;
    loop {
        let args = format!(r#"{{"writes_offset":{offset},"max_response_bytes":4096}}"#);
        let page = ask(many_procedures(), &args);
        assert!(page.to_text().len() <= 4096);
        let rows = writes(&page);
        assert!(!rows.is_empty() && rows.len() < 200);
        offset += rows.len() as i64;
        delivered.extend(rows);
        if at(&page, "writes.has_more").as_bool() == Some(false) {
            break;
        }
        assert_eq!(at(&page, "writes.next_offset").as_i64(), Some(offset));
        assert!(
            at(&page, "hint")
                .as_str()
                .unwrap()
                .contains("max_response_bytes=4096")
        );
    }
    assert_eq!(delivered.len(), ROWS);
    delivered.sort();
    delivered.dedup();
    assert_eq!(delivered.len(), ROWS);

    let after_end = ask(
        many_procedures(),
        &format!(r#"{{"writes_offset":{}}}"#, i64::MAX),
    );
    assert_eq!(at(&after_end, "writes.count").as_i64(), Some(0));
    assert_eq!(at(&after_end, "writes.has_more").as_bool(), Some(false));
    let tiny = ask(
        many_procedures(),
        r#"{"writes_offset":0,"max_response_bytes":64}"#,
    );
    assert!(at(&tiny, "error").as_str().unwrap().contains("бюджет"));
}

/// Общий предел укорачивает и список записей сводного ответа: курсор идёт за показанным.
#[test]
fn cursor_of_the_summary_follows_the_rows_shown() {
    let result = ask(many_procedures(), r#"{"max_response_bytes":8000}"#);
    let shown = at(&result, "writes.rows").as_array().unwrap().len() as i64;
    assert!(shown > 0 && shown < 200);
    assert_eq!(at(&result, "writes.next_offset").as_i64(), Some(shown));
    assert_eq!(at(&result, "writes.count").as_i64(), Some(shown));
    assert_eq!(at(&result, "writes.total").as_i64(), Some(ROWS as i64));
}
