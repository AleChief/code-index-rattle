//! Обработчики, имя которых код отдаёт платформе строкой: оповещения и ожидание (#251 оригинала).

mod support;

use ci_bsl_tools::callbacks::callback_bindings;
use ci_json::Json;
use ci_tools::bindings::Bindings;
use support::{Loader, Tables};

const FORM: &str = "Catalogs/А/Forms/Ф/Ext/Form/Module.bsl";
const COMMON: &str = "CommonModules/ОбщийКлиент/Ext/Module.bsl";

/// Модули: путь и процедуры — имя и тело.
fn load(files: &[(&str, &[(&str, &str)])]) -> Tables {
    let mut loader = Loader::default();
    let mut number = 0;
    for (path, procedures) in files {
        number += 1;
        let row = format!(r#"[[{number},"{path}","bsl"]]"#);
        loader.rows("files", "id path language", &row);
        for (at, (name, body)) in procedures.iter().enumerate() {
            let text = format!("Процедура {name}()\n{body}\nКонецПроцедуры");
            let line = at * 10 + 1;
            let row = format!(
                r#"[[{number},"{name}",{line},{},{}]]"#,
                line + 3,
                Json::text(text.as_str()).to_text()
            );
            loader.rows("functions", "file_id name line_start line_end body", &row);
        }
    }
    loader.finish("")
}

/// Кто назначил `name`: «процедура — файл определения».
fn found(tables: &Tables, name: &str, path: Option<&str>) -> Vec<String> {
    let mut out = Vec::new();
    for binding in callback_bindings(&tables.repo(), name, path) {
        assert_eq!(
            binding.get("kind").unwrap().as_str(),
            Some("callback_binding")
        );
        let caller = binding.get("caller").unwrap().as_str().unwrap();
        let target = binding.get("definition").and_then(|path| path.as_str());
        out.push(format!("{caller} — {}", target.unwrap_or("?")));
    }
    out
}

/// Имя литералом, модуль — свой или общий; регистр, английские слова и перенос строки не важны.
#[test]
fn handler_named_by_a_literal_is_bound() {
    for (body, by) in [
        (
            "О = Новый ОписаниеОповещения(\"После\", ЭтотОбъект);",
            "Новый ОписаниеОповещения",
        ),
        (
            "О = новый описаниеоповещения(\n\t\"ПОСЛЕ\", // кто\n\tЭтаФорма, Доп(1, 2));",
            "Новый ОписаниеОповещения",
        ),
        (
            "Show(New NotifyDescription(\"После\", ThisObject, Data));",
            "Новый ОписаниеОповещения",
        ),
        (
            "О = Новый ОписаниеОповещения(\"Другой\", ЭтотОбъект, Доп(1, 2), \"После\", ЭтотОбъект);",
            "Новый ОписаниеОповещения",
        ),
        (
            "ПодключитьОбработчикОжидания(\"После\", 0.1, Истина);",
            "ПодключитьОбработчикОжидания",
        ),
        (
            "ЭтаФорма.ПодключитьОбработчикОжидания(\"После\", 1);",
            "ПодключитьОбработчикОжидания",
        ),
    ] {
        let tables = load(&[(FORM, &[("Начать", body), ("После", "А = 1;")])]);
        let want = [format!("{by}(\"После\") в Начать — {FORM}")];
        assert_eq!(found(&tables, "После", None), want, "{body}");
        assert_eq!(found(&tables, "После", Some(FORM)), want, "{body}");
        assert!(found(&tables, "После", Some(COMMON)).is_empty(), "{body}");
        // Общие инструменты получают их вместе с остальными привязками.
        let repo = tables.repo();
        assert_eq!(repo.declarative_callers(&tables.index, "После").len(), 1);
        let bindings = repo.bindings_of_definition(&tables.index, "После", FORM);
        assert_eq!(bindings.len(), 1);
        assert_eq!(bindings[0].get("line").unwrap().as_i64(), Some(1));
        assert_eq!(bindings[0].get("path").unwrap().as_str(), Some(FORM));
    }
}

/// Имя с модулем: у тёзок в разных модулях привязки свои.
#[test]
fn handler_of_a_common_module_is_bound_to_it() {
    let body = "О = Новый ОписаниеОповещения(\"После\", общийклиент, Доп);";
    let tables = load(&[
        (FORM, &[("Начать", body), ("После", "А = 1;")]),
        (COMMON, &[("После", "А = 1;")]),
    ]);
    let want = [format!(
        "Новый ОписаниеОповещения(\"После\") в Начать — {COMMON}"
    )];
    assert_eq!(found(&tables, "После", None), want);
    assert_eq!(found(&tables, "После", Some(COMMON)), want);
    assert!(found(&tables, "После", Some(FORM)).is_empty());
}

/// Неоднозначное и похожее привязкой не становится.
#[test]
fn doubtful_handlers_are_left_out() {
    for body in [
        // Модуль — переменная, выражение или пропущен.
        "О = Новый ОписаниеОповещения(\"После\", Форма);",
        "О = Новый ОписаниеОповещения(\"После\", ЭтотОбъект.Владелец);",
        "О = Новый ОписаниеОповещения(\"После\");",
        "О = Новый ОписаниеОповещения(\"После\", , ЭтотОбъект);",
        // Имя собирается или это часть строки.
        "О = Новый ОписаниеОповещения(\"После\" + Б, ЭтотОбъект);",
        "О = Новый ОписаниеОповещения(\"После записи\", ЭтотОбъект);",
        "О = Новый ОписаниеОповещения(Имя, ЭтотОбъект, \"После\", ЭтотОбъект);",
        // Комментарий, строка и чужой метод с тем же именем.
        "// О = Новый ОписаниеОповещения(\"После\", ЭтотОбъект);",
        "О = \"Новый ОписаниеОповещения(\"\"После\"\", ЭтотОбъект)\";",
        "О = ОписаниеОповещения(\"После\", ЭтотОбъект);",
        "Форма.ПодключитьОбработчикОжидания(\"После\", 1);",
        // Оборванный вызов.
        "О = Новый ОписаниеОповещения(\"После\", ЭтотОбъект",
        "О = Новый ОписаниеОповещения(\"После\", ЭтотОбъект;",
    ] {
        let tables = load(&[(FORM, &[("Начать", body), ("После", "А = 1;")])]);
        assert!(found(&tables, "После", None).is_empty(), "{body}");
    }
    // Вне формы обработчик ожидания ищет платформа: свой модуль тут ни при чём.
    let body = "ПодключитьОбработчикОжидания(\"После\", 1);";
    let tables = load(&[(COMMON, &[("Начать", body), ("После", "А = 1;")])]);
    assert!(found(&tables, "После", None).is_empty());
    // В своём модуле процедуры нет, а в чужом есть; общих модулей с этим именем два.
    let own = "О = Новый ОписаниеОповещения(\"После\", ЭтотОбъект);";
    let common = "О = Новый ОписаниеОповещения(\"После\", ОбщийКлиент);";
    let tables = load(&[
        (FORM, &[("Начать", own), ("Ещё", common)]),
        (COMMON, &[("После", "А = 1;")]),
        (
            "Р/CommonModules/ОбщийКлиент/Ext/Module.bsl",
            &[("После", "А = 1;")],
        ),
    ]);
    assert!(found(&tables, "После", None).is_empty());
}

/// Обычная форма: `ЭтотОбъект` — объект, а сама форма — `ЭтаФорма`. Модуль лежит в `Form.bin`
/// или распакован рядом с ним. Вне формы `ЭтаФорма` — имя параметра.
#[test]
fn own_module_depends_on_the_kind_of_the_module() {
    const BIN: &str = "Catalogs/А/Forms/Ф/Ext/Form.bin";
    let object = "О = Новый ОписаниеОповещения(\"После\", ЭтотОбъект);";
    let form = "О = Новый ОписаниеОповещения(\"После\", ЭтаФорма);";
    let idle = "ЭтотОбъект.ПодключитьОбработчикОжидания(\"После\", 1);";
    let of = |path: &str, body: &str, with_bin: bool| {
        let mut files: Vec<(&str, &[(&str, &str)])> = Vec::new();
        let own = [("Начать", body), ("После", "А = 1;")];
        files.push((path, &own));
        if with_bin {
            files.push((BIN, &[]));
        }
        !found(&load(&files), "После", None).is_empty()
    };
    for (path, with_bin, want) in [
        (FORM, false, [true, true, true]),
        (FORM, true, [false, true, false]),
        (BIN, false, [false, true, false]),
        (COMMON, false, [true, false, false]),
    ] {
        let got = [object, form, idle].map(|body| of(path, body, with_bin));
        assert_eq!(got, want, "{path} {with_bin}");
    }
}

/// Длинный список режется, и ответ об этом говорит.
#[test]
fn long_list_is_cut_with_a_note() {
    let body = "О = Новый ОписаниеОповещения(\"После\", ЭтотОбъект);";
    let names: Vec<String> = (0..30).map(|at| format!("Начать{at}")).collect();
    let mut procedures: Vec<(&str, &str)> =
        names.iter().map(|name| (name.as_str(), body)).collect();
    procedures.push(("После", "А = 1;"));
    let tables = load(&[(FORM, &procedures)]);
    let bindings = callback_bindings(&tables.repo(), "После", None);
    assert_eq!(bindings.len(), 21);
    let last = bindings[20].get("caller").unwrap().as_str().unwrap();
    assert!(last.contains("всего назначений 30, показано 20"), "{last}");
}

/// Обычные вызовы `После(ЭтотОбъект)` предел просмотра не расходуют: назначение за ними видно.
#[test]
fn plain_calls_do_not_hide_a_callback() {
    let call = "Общий.После(ЭтотОбъект);";
    let error = "О = Новый ОписаниеОповещения(\"Другой\", ЭтотОбъект, , \"После\", ЭтотОбъект);";
    let names: Vec<String> = (0..600).map(|at| format!("Вызов{at}")).collect();
    let mut procedures: Vec<(&str, &str)> =
        names.iter().map(|name| (name.as_str(), call)).collect();
    procedures.push(("Начать", error));
    procedures.push(("После", "А = 1;"));
    let tables = load(&[(FORM, &procedures)]);
    let want = [format!(
        "Новый ОписаниеОповещения(\"После\") в Начать — {FORM}"
    )];
    assert_eq!(found(&tables, "После", None), want);
}

/// Просмотрено не всё и ничего не найдено: пустой ответ без отметки значил бы «назначений нет».
#[test]
fn an_unfinished_search_says_so() {
    let call = "О = Новый ОписаниеОповещения(\"Другой\", ЭтотОбъект); Общий.После(ЭтотОбъект);";
    let names: Vec<String> = (0..600).map(|at| format!("Вызов{at}")).collect();
    let mut procedures: Vec<(&str, &str)> =
        names.iter().map(|name| (name.as_str(), call)).collect();
    procedures.push(("После", "А = 1;"));
    let tables = load(&[(FORM, &procedures)]);
    let want = "Обработчик по имени строкой: просмотрены не все процедуры, где есть это имя — ?";
    assert_eq!(found(&tables, "После", None), [want]);
}
