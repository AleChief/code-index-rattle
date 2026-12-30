//! Команда `enrich`. Случаи — из тестов `enrichment/{batch,prompt,signature}.rs` оригинала;
//! вместо модели отвечает сервер внутри теста.

mod common;

#[path = "../src/chat.rs"]
#[allow(dead_code)]
mod chat;
#[path = "../src/fields.rs"]
#[allow(dead_code)]
mod fields;

use chat::{read_answer, read_words};
use ci_json::Json;
use common::text;
use common::web::{Client, Fake, Home, fake, wait};
use std::process::Output;
use std::time::Duration;

const MODULE: &str = "CommonModules/Расчёт/Ext/Module.bsl";
const TWO: &str = "Процедура Старт() Экспорт\n\tА = 1;\nКонецПроцедуры\n\nФункция Итог()\n\tВозврат 2;\nКонецФункции\n";

fn model(answers: &'static [(u16, &'static str)]) -> Fake {
    fake("127.0.0.1", answers)
}

fn said(words: &str) -> &'static str {
    let answer = format!(
        r#"{{"choices":[{{"message":{{"role":"assistant","content":{}}}}}]}}"#,
        Json::text(words).to_text()
    );
    Box::leak(answer.into_boxed_str())
}

fn ok(words: &str) -> &'static [(u16, &'static str)] {
    Box::leak(vec![(200, said(words))].into_boxed_slice())
}

/// Папка с конфигурацией 1С и готовым индексом.
fn home(name: &str) -> Home {
    let home = Home::new(name);
    let root = home.repo("erp", &[("Configuration.xml", "<a/>"), (MODULE, TWO)]);
    let done = home.run(&["index", &root]);
    assert!(done.status.success(), "{}", text(&done.stderr));
    home
}

fn setting(home: &Home, model: &str, url: &str, more: &str) {
    let text =
        format!("[enrichment]\nenabled = true\nurl = \"{url}\"\nmodel = \"{model}\"\n{more}");
    std::fs::write(format!("{}/daemon.toml", home.dir), text).unwrap();
}

fn at(port: u16) -> String {
    format!("http://127.0.0.1:{port}/v1/chat/completions")
}

fn enrich(home: &Home, more: &[&str]) -> Output {
    let root = format!("{}/erp", home.dir);
    let mut words = vec!["enrich", "--path", root.as_str()];
    words.extend_from_slice(more);
    home.run(&words)
}

fn refused(home: &Home, more: &[&str]) -> String {
    let done = enrich(home, more);
    assert_eq!(done.status.code(), Some(1), "{}", text(&done.stdout));
    assert_eq!(text(&done.stdout), "");
    text(&done.stderr).to_string()
}

fn search(home: &Home, word: &str) -> Json {
    let root = format!("{}/erp", home.dir);
    let done = home.run(&[
        "call",
        "--path",
        &root,
        "search_terms",
        &format!(r#"{{"query":"{word}"}}"#),
    ]);
    Json::parse(text(&done.stdout)).unwrap()
}

fn found(home: &Home, word: &str) -> Vec<(String, String)> {
    let answer = search(home, word);
    let rows = answer.get("result").unwrap_or(&answer);
    let rows = rows.get("results").unwrap_or(rows).as_array().unwrap();
    rows.iter()
        .map(|row| {
            let part = |name| row.get(name).unwrap().as_str().unwrap().to_string();
            (part("proc_key"), part("signature"))
        })
        .collect()
}

#[test]
fn words_of_the_model_are_found_and_survive_a_new_index() {
    let home = home("enrich-found");
    let model = model(ok("1. маржинальность\n2. себестоимость"));
    setting(&home, "m1", &at(model.port), "");
    assert_eq!(found(&home, "маржинальность"), []);

    let done = enrich(&home, &["--reenrich"]);
    assert!(done.status.success(), "{}", text(&done.stderr));
    assert_eq!(
        text(&done.stdout),
        "enrichment: attempted=2, written=2, empty=0, failed=0\n"
    );
    let signature = "openai_compatible:m1".to_string();
    let want = vec![
        (format!("{MODULE}::Старт"), signature.clone()),
        (format!("{MODULE}::Итог"), signature),
    ];
    let mut rows = found(&home, "маржинальность");
    rows.sort_by_key(|row| std::cmp::Reverse(row.0.clone()));
    assert_eq!(rows, want);

    // Правка модуля пересчитывает данные 1С, но не слова модели.
    let file = format!("{}/erp/{MODULE}", home.dir);
    std::fs::write(file, format!("{TWO}\nПроцедура Новая()\nКонецПроцедуры\n")).unwrap();
    assert!(
        home.run(&["index", &format!("{}/erp", home.dir)])
            .status
            .success()
    );
    assert_eq!(found(&home, "маржинальность").len(), 2);
    assert_eq!(found(&home, "новая").len(), 1);
}

#[test]
fn request_carries_the_prompt_the_procedure_and_the_key() {
    let home = home("enrich-request");
    let model = model(ok("слово"));
    let more = "api_key_env = \"CI_TEST_KEY\"\nprompt_template = \"Назови слова\"\n";
    setting(&home, "m1", &at(model.port), more);
    let root = format!("{}/erp", home.dir);
    let done = home
        .command(&["enrich", "-p", &root, "--reenrich", "--limit=1"])
        .env("CI_TEST_KEY", "sk-7f3a")
        .output()
        .unwrap();
    assert!(done.status.success(), "{}", text(&done.stderr));
    assert!(!text(&done.stderr).contains("7f3a"));
    let request = model.requests.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(
        request
            .head
            .starts_with("POST /v1/chat/completions HTTP/1.1\r\n")
    );
    assert!(
        request
            .head
            .to_lowercase()
            .contains("\r\nauthorization: bearer sk-7f3a\r\n")
    );
    let body = "Процедура `Старт`:\n\nПроцедура Старт() Экспорт\n\tА = 1;\nКонецПроцедуры";
    let want = format!(
        r#"{{"model":"m1","messages":[{{"role":"system","content":"Назови слова"}},{{"role":"user","content":{}}}],"temperature":0.2}}"#,
        Json::text(body).to_text()
    );
    assert_eq!(request.body.to_text(), want);
}

#[test]
fn procedures_that_have_words_are_skipped() {
    let home = home("enrich-skip");
    let model = model(ok("слово"));
    setting(&home, "m1", &at(model.port), "");
    // Посчитанные при индексации слова есть у обеих, но от модели их ещё нет.
    let done = enrich(&home, &["--confirm", "--limit", "1"]);
    assert!(text(&done.stdout).contains("attempted=1, written=1"));
    assert!(text(&enrich(&home, &[]).stdout).contains("К отправке процедур: 1,"));
    let done = enrich(&home, &["--confirm"]);
    assert!(text(&done.stdout).contains("attempted=1, written=1"));
    let done = enrich(&home, &["--confirm"]);
    assert_eq!(
        text(&done.stdout),
        "enrichment: attempted=0, written=0, empty=0, failed=0\n"
    );
    assert_eq!(model.count(), 2);
}

/// Тест оригинала `sending_needs_explicit_confirmation`: без явного ключа тексты никуда не уходят.
#[test]
fn sending_needs_explicit_confirmation() {
    let home = home("enrich-confirm");
    let model = model(ok("слово"));
    setting(&home, "m1", &at(model.port), "");
    for (more, count) in [(&[][..], 2), (&["--limit", "1"][..], 1)] {
        let done = enrich(&home, more);
        assert!(done.status.success());
        let said = text(&done.stdout);
        let named = format!("К отправке процедур: {count}, модель openai_compatible:m1.");
        assert!(said.contains(&named), "{said}");
        assert!(said.contains("--confirm"), "{said}");
    }
    assert_eq!(model.count(), 0);
    assert_eq!(found(&home, "слово"), []);
}

#[test]
fn limit_is_respected_and_leaves_no_signature() {
    let home = home("enrich-limit");
    let model = model(ok("слово"));
    setting(&home, "m1", &at(model.port), "");
    let done = enrich(&home, &["--reenrich", "--limit", "1"]);
    assert!(text(&done.stdout).contains("attempted=1, written=1"));
    assert!(text(&done.stderr).contains("подпись НЕ обновлена (прогон был ограничен"));
    assert_eq!(model.count(), 1);
    assert!(
        !std::path::Path::new(&format!("{}/erp/.code-index/enrichment.json", home.dir)).exists()
    );
}

#[test]
fn another_model_is_noticed_until_everything_is_done_again() {
    let home = home("enrich-mixed");
    let model = model(ok("слово"));
    let file = format!("{}/erp/.code-index/enrichment.json", home.dir);
    setting(&home, "old", &at(model.port), "");
    assert!(enrich(&home, &["--reenrich"]).status.success());
    let old = std::fs::read_to_string(&file).unwrap();
    assert_eq!(old, "{\"signature\":\"openai_compatible:old\"}\n");

    setting(&home, "new", &at(model.port), "");
    let done = enrich(&home, &["--confirm"]);
    assert!(
        text(&done.stderr).contains("(openai_compatible:old) != конфиг (openai_compatible:new)")
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), old);

    assert!(enrich(&home, &["--reenrich"]).status.success());
    let new = std::fs::read_to_string(&file).unwrap();
    assert_eq!(new, "{\"signature\":\"openai_compatible:new\"}\n");
}

#[test]
fn empty_answers_keep_the_counted_words() {
    let home = home("enrich-empty");
    let model = model(ok(" ,, \n"));
    setting(&home, "m1", &at(model.port), "");
    let done = enrich(&home, &["--reenrich"]);
    assert!(text(&done.stdout).contains("attempted=2, written=0, empty=2, failed=0"));
    assert_eq!(found(&home, "старт")[0].1, "mech:v1");
}

#[test]
fn a_refusal_is_not_repeated_and_hides_the_key() {
    let home = home("enrich-refusal");
    let model = model(&[(401, r#"{"error":"wrong key sk-7f3a"}"#)]);
    setting(
        &home,
        "m1",
        &at(model.port),
        "api_key_env = \"CI_TEST_KEY\"\n",
    );
    let root = format!("{}/erp", home.dir);
    let done = home
        .command(&["enrich", "-p", &root, "--reenrich", "--limit", "1"])
        .env("CI_TEST_KEY", "sk-7f3a")
        .output()
        .unwrap();
    // Отказы модели — не ошибка команды, как у оригинала.
    assert_eq!(done.status.code(), Some(0));
    assert!(text(&done.stdout).contains("written=0, empty=0, failed=1"));
    let log = text(&done.stderr);
    assert!(
        log.contains(
            "chat-completions 401 Unauthorized (без retry): {\"error\":\"wrong key ***\"}"
        ),
        "{log}"
    );
    assert!(!log.contains("7f3a"));
    assert_eq!(model.count(), 1);
}

#[test]
fn a_busy_service_is_asked_again() {
    let home = home("enrich-again");
    let answers = vec![(503, "busy"), (500, "busy"), (200, said("слово"))];
    let model = model(Box::leak(answers.into_boxed_slice()));
    setting(&home, "m1", &at(model.port), "batch_size = 1\n");
    let done = enrich(&home, &["--reenrich", "--limit", "1"]);
    assert!(text(&done.stdout).contains("written=1, empty=0, failed=0"));
    assert_eq!(model.count(), 3);
}

#[test]
fn answers_of_another_shape_are_errors() {
    for (name, answer, message) in [
        (
            "a",
            "не JSON",
            "не удалось распарсить chat-completions ответ",
        ),
        ("b", r#"{"choices":[]}"#, "без choices[0].message.content"),
        (
            "c",
            r#"{"choices":[{"message":{"content":null}}]}"#,
            "без choices[0].message.content",
        ),
        ("d", r#"{"error":"x"}"#, "нет choices"),
    ] {
        let home = home(format!("enrich-shape-{name}").as_str());
        let model = model(Box::leak(vec![(200, answer)].into_boxed_slice()));
        setting(&home, "m1", &at(model.port), "");
        let done = enrich(&home, &["--reenrich", "--limit", "1"]);
        assert!(text(&done.stdout).contains("failed=1"));
        assert!(
            text(&done.stderr).contains(message),
            "{}",
            text(&done.stderr)
        );
        assert_eq!(model.count(), 1);
    }
}

/// Слова из испорченного ответа попали бы в индекс.
#[test]
fn an_answer_that_is_not_utf8_is_an_error() {
    let body = b"{\"choices\":[{\"message\":{\"content\":\"a\xff\"}}]}";
    let message = read_answer(body).unwrap_err();
    assert!(message.contains("не в UTF-8"), "{message}");
    assert_eq!(read_answer(said("слово").as_bytes()).unwrap(), "слово");
}

#[test]
fn a_redirect_is_explained_and_not_repeated() {
    let home = home("enrich-redirect");
    let model = model(&[(307, "")]);
    setting(&home, "m1", &at(model.port), "");
    let done = enrich(&home, &["--reenrich", "--limit", "1"]);
    assert!(text(&done.stdout).contains("failed=1"));
    let log = text(&done.stderr);
    assert!(log.contains("конечный адрес"), "{log}");
    assert_eq!(model.count(), 1);
}

#[test]
fn https_and_wrong_addresses_are_explained_without_the_address() {
    let home = home("enrich-https");
    setting(&home, "m1", "https://user:sk-7f3a@api.example/v1", "");
    let message = refused(&home, &["--reenrich"]);
    assert!(
        message.contains("не умеет шифрованных соединений (TLS)"),
        "{message}"
    );
    assert!(
        message.contains("url = \"http://127.0.0.1:ПОРТ/"),
        "{message}"
    );
    assert!(!message.contains("7f3a"));
    for url in [
        "http://user:sk-7f3a@127.0.0.1/v1",
        "http://",
        "ftp://a",
        "a",
    ] {
        setting(&home, "m1", url, "");
        let message = refused(&home, &["--reenrich"]);
        assert!(
            message.contains("нужен адрес вида http://ХОСТ:ПОРТ/ПУТЬ"),
            "{message}"
        );
        assert!(!message.contains("7f3a"));
    }
}

#[test]
fn settings_are_checked_before_the_index() {
    let home = home("enrich-settings");
    let file = format!("{}/daemon.toml", home.dir);
    let _ = std::fs::remove_file(&file);
    assert!(refused(&home, &[]).starts_with("Error: В daemon.toml нет секции [enrichment]"));
    std::fs::write(&file, "[enrichment]\nurl = \"http://a\"\nmodel = \"m\"\n").unwrap();
    assert!(refused(&home, &[]).contains("[enrichment].enabled=false"));
    setting(&home, "", "http://a", "");
    assert!(refused(&home, &[]).contains("обязательны поля url и model"));
    assert!(
        refused(&home, &["--config", "/нет/daemon.toml"]).contains("чтение /нет/daemon.toml: ")
    );
    // Свои параметры команда разбирает сама, поэтому код 1, а не 2.
    assert!(
        refused(&home, &["--wrong"])
            .starts_with("Error: error: unexpected argument '--wrong' found")
    );

    setting(
        &home,
        "m1",
        "http://127.0.0.1:1/v1",
        "api_key_env = \"CI_TEST_NO_KEY\"\n",
    );
    let message = refused(&home, &["--reenrich"]);
    assert!(
        message.contains("env-переменная CI_TEST_NO_KEY не задана (api_key_env)"),
        "{message}"
    );
    let empty = common::folder("enrich-no-index");
    let done = home.run(&["enrich", "-p", &empty]);
    assert!(
        text(&done.stderr).contains("Индекс не найден: "),
        "{}",
        text(&done.stderr)
    );
    assert!(home.run(&["index", &empty]).status.success());
    let done = home.run(&["enrich", "-p", &empty]);
    assert!(
        text(&done.stderr).contains("это не конфигурация 1С"),
        "{}",
        text(&done.stderr)
    );
}

#[test]
fn an_interrupted_run_keeps_the_answers() {
    let mut home = home("enrich-killed");
    let answers = vec![(200, said("уцелевшее")), (503, "busy")];
    let model = model(Box::leak(answers.into_boxed_slice()));
    setting(&home, "m1", &at(model.port), "batch_size = 1\n");
    let root = format!("{}/erp", home.dir);
    let number = home.start(&["enrich", "--path", &root, "--reenrich"]);
    let mut count = 0;
    wait("второй вопрос", || {
        count += model.count();
        if count > 1 { Some(()) } else { None }
    });
    home.kill(number);
    assert_eq!(found(&home, "уцелевшее").len(), 1);
}

/// Сервер запущен во время `enrich`: индекс не меняется, меняются только слова.
#[test]
fn a_running_server_finds_the_new_words() {
    let mut home = home("enrich-serve");
    let model = model(ok("свежее"));
    setting(&home, "m1", &at(model.port), "");
    let root = format!("{}/erp", home.dir);
    let lock = ci_daemon::lock::acquire_index(&root).unwrap();
    let port = home.start_serve(&["--path", &format!("erp={root}")]);
    let client = Client::connect(port);
    let arguments = r#"{"repo":"erp","query":"свежее"}"#;
    let before = client.call("search_terms", arguments).to_text();
    assert!(!before.contains(MODULE), "{before}");
    lock.release();
    let done = enrich(&home, &["--reenrich"]);
    assert!(done.status.success(), "{}", text(&done.stderr));
    let after = client.call("search_terms", arguments).to_text();
    assert!(after.contains(MODULE), "{after}");
}

/// Описание справочника длиннее `max_file_size`: в индекс оно не попадает, но данные 1С строятся
/// и по нему.
const CATALOG: &str = "Catalogs/Товары.xml";

const CONFIGURATION: &str = "<MetaDataObject xmlns=\"http://v8.1c.ru/8.3/MDClasses\"><Configuration>\
    <Properties><Name>Проба</Name></Properties><ChildObjects><Catalog>Товары</Catalog>\
    </ChildObjects></Configuration></MetaDataObject>";

fn catalog(synonym: &str) -> String {
    format!(
        "<MetaDataObject xmlns=\"http://v8.1c.ru/8.3/MDClasses\" \
         xmlns:v8=\"http://v8.1c.ru/8.1/data/core\"><Catalog><Properties><Name>Товары</Name>\
         <Synonym><v8:item><v8:lang>ru</v8:lang><v8:content>{synonym}</v8:content></v8:item>\
         </Synonym></Properties></Catalog></MetaDataObject>\n<!--{}-->\n",
        "-".repeat(3000).replace("--", "- ")
    )
}

/// `enrich` всё время пишет данные 1С такими, какими застал их в начале. Правки, которые сервер
/// увидел с тех пор, пропасть не должны, а слова должны найтись. `edit` приходит до записи слов,
/// `late` — вместе с ней. Папку сервер сверяет не чаще раза в 100 мс, поэтому вызов сразу после
/// другого (`is_busy`) и вызов после простоя идут разными путями.
fn words_written_after(
    name: &str,
    is_busy: bool,
    edit: fn(&str),
    late: fn(&str),
) -> (String, String, String) {
    let mut home = Home::new(name);
    let root = home.repo(
        "erp",
        &[
            ("Configuration.xml", CONFIGURATION),
            (MODULE, TWO),
            (CATALOG, &catalog("Прежний")),
            (".code-index/config.json", "{\"max_file_size\": 2000}"),
        ],
    );
    assert!(home.run(&["index", &root]).status.success());
    let model = model(ok("свежее"));
    setting(&home, "m1", &at(model.port), "");
    let file = format!("{root}/.code-index/bsl.rattle");
    let before = std::fs::read(&file).unwrap();
    assert!(enrich(&home, &["--reenrich"]).status.success());
    let written = format!("{file}.written");
    std::fs::rename(&file, &written).unwrap();
    std::fs::write(&file, before).unwrap();

    // Индекс занят, как во время `enrich`: сервер только читает.
    let lock = ci_daemon::lock::acquire_index(&root).unwrap();
    let port = home.start_serve(&["--path", &format!("erp={root}")]);
    // В одном сеансе уже выданные строки не повторяются.
    let call = |tool: &str, arguments: &str| Client::connect(port).call(tool, arguments).to_text();
    let words = || {
        let arguments = r#"{"repo":"erp","query":"свежее"}"#;
        call("search_terms", arguments)
    };
    let synonym = || {
        let arguments =
            r#"{"repo":"erp","sql":"SELECT synonym FROM metadata_objects WHERE name = 'Товары'"}"#;
        call("bsl_sql", arguments)
    };
    assert!(!words().contains(MODULE));
    assert!(synonym().contains("Прежний"), "{}", synonym());
    edit(&root);
    let seen = || {
        let modules = r#"{"repo":"erp","query":"Новая"}"#;
        let found = call("search_function", modules);
        found.contains(MODULE) || synonym().contains("Новый")
    };
    let is_edited = std::fs::read_to_string(format!("{root}/{MODULE}")).unwrap() != TWO
        || std::fs::read_to_string(format!("{root}/{CATALOG}")).unwrap() != catalog("Прежний");
    if is_edited {
        wait("правка", || if seen() { Some(()) } else { None });
    }
    if is_busy {
        synonym();
    } else {
        std::thread::sleep(Duration::from_millis(400));
    }
    std::fs::rename(&written, &file).unwrap();
    late(&root);
    let first = (words(), synonym());
    // Следующая сверка папки ничего не портит.
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!((words(), synonym()), first);
    let modules = r#"{"repo":"erp","query":"Новая"}"#;
    let function = call("search_function", modules);
    lock.release();
    (first.0, first.1, function)
}

fn nothing(_: &str) {}

#[test]
fn new_words_do_not_bring_old_data_back() {
    for is_busy in [true, false] {
        let (words, synonym, _) = words_written_after(
            "enrich-side",
            is_busy,
            |root| std::fs::write(format!("{root}/{CATALOG}"), catalog("Новый")).unwrap(),
            nothing,
        );
        assert!(words.contains(MODULE), "{is_busy}: {words}");
        assert!(
            synonym.contains("Новый") && !synonym.contains("Прежний"),
            "{is_busy}: {synonym}"
        );
    }
}

#[test]
fn new_words_are_found_after_an_edit_of_a_module() {
    for is_busy in [true, false] {
        let (words, synonym, function) = words_written_after(
            "enrich-module",
            is_busy,
            |root| {
                let text = format!("{TWO}\nПроцедура Новая()\nКонецПроцедуры\n");
                std::fs::write(format!("{root}/{MODULE}"), text).unwrap();
            },
            nothing,
        );
        assert!(words.contains(MODULE), "{is_busy}: {words}");
        assert!(synonym.contains("Прежний"), "{is_busy}: {synonym}");
        assert!(function.contains(MODULE), "{is_busy}: {function}");
    }
}

#[test]
fn new_words_are_found_when_another_file_changes_at_the_same_time() {
    for is_busy in [true, false] {
        let (words, _, _) = words_written_after("enrich-other", is_busy, nothing, |root| {
            std::fs::write(format!("{root}/README.txt"), "новый текст").unwrap();
        });
        assert!(words.contains(MODULE), "{is_busy}: {words}");
    }
}

#[test]
fn a_running_owner_of_the_index_is_respected() {
    let home = home("enrich-busy");
    setting(&home, "m1", "http://127.0.0.1:1/v1", "");
    let root = format!("{}/erp", home.dir);
    let lock = ci_daemon::lock::acquire_index(&root).unwrap();
    let message = refused(&home, &["--reenrich"]);
    assert!(message.contains("Обогащение пути уже запущен"), "{message}");
    lock.release();
}

#[test]
fn list_marks_and_repeated_commas_are_removed() {
    let words = |answer: &str| read_words(answer).unwrap();
    assert_eq!(
        words("1. товары\n2. склад\n3. проведение"),
        "товары, склад, проведение"
    );
    assert_eq!(
        words("- скидки\n• оплата\n* комиссия"),
        "скидки, оплата, комиссия"
    );
    assert_eq!(words("12) a\n3: b\n4 c\n2024"), "a, b, 4 c, 2024");
    assert_eq!(
        words("товары, склад, проведение"),
        "товары, склад, проведение"
    );
    assert_eq!(
        words("товары,  ,склад\n\nпроведение"),
        "товары, склад, проведение"
    );
    assert_eq!(words(" a  b\t c , "), "a b c");
    for empty in ["", "   \n\n   ", ",,,,,,", "-\n1."] {
        assert_eq!(read_words(empty), None);
    }
}

#[test]
fn a_long_body_is_cut_by_characters() {
    let home = Home::new("enrich-long");
    let long = "а".repeat(20_000);
    let module = format!("Процедура Длинная()\n\t// {long}\nКонецПроцедуры\n");
    let root = home.repo(
        "erp",
        &[("Configuration.xml", "<a/>"), (MODULE, module.as_str())],
    );
    assert!(home.run(&["index", &root]).status.success());
    let model = model(ok("слово"));
    setting(&home, "m1", &at(model.port), "");
    assert!(enrich(&home, &["--reenrich"]).status.success());
    let request = model.requests.recv_timeout(Duration::from_secs(5)).unwrap();
    let messages = request.body.get("messages").unwrap().as_array().unwrap();
    let question = messages[1].get("content").unwrap().as_str().unwrap();
    assert!(question.ends_with("аа\n…(обрезано)…"));
    let extra = "Процедура `Длинная`:\n\n\n…(обрезано)…".chars().count();
    assert_eq!(question.chars().count(), 16_000 + extra);
}
