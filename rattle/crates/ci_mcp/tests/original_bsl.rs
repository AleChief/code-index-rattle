//! Поведение части 1С, которое проверяют собственные тесты оригинала (`bsl-extension`),
//! через готовую программу.

mod common;

use common::text;
use common::web::{Client, Home, fake, wait};

const HEAD: &str = "[daemon]\nhttp_port = 0\n[mcp]\ndedup_enabled = false";
const CONFIGURATION: &str = r#"<MetaDataObject xmlns="http://v8.1c.ru/8.3/MDClasses"><Configuration><Properties><Name>Т</Name></Properties><ChildObjects><CommonModule>Цены</CommonModule></ChildObjects></Configuration></MetaDataObject>"#;
const OBJECT: &str = r#"<MetaDataObject xmlns="http://v8.1c.ru/8.3/MDClasses"><CommonModule uuid="u-1"><Properties><Name>Цены</Name></Properties></CommonModule></MetaDataObject>"#;
const MODULE: &str = "CommonModules/Цены/Ext/Module.bsl";

fn versions(version: &str) -> String {
    format!(
        r#"<ConfigDumpInfo><ConfigVersions><Metadata name="CommonModule.Цены" id="u-1" configVersion="{version}"/></ConfigVersions></ConfigDumpInfo>"#
    )
}

fn home(name: &str) -> Home {
    let home = Home::new(name);
    let files = [
        ("Configuration.xml", CONFIGURATION),
        ("ConfigDumpInfo.xml", &versions("v1")),
        ("CommonModules/Цены.xml", OBJECT),
        (
            MODULE,
            "Процедура Первая()\nКонецПроцедуры\nПроцедура Вторая()\nКонецПроцедуры\n",
        ),
    ];
    home.repo("r", &files);
    home
}

/// Строки запроса одной записью JSON.
fn rows(client: &Client, sql: &str) -> String {
    let answer = client.call("bsl_sql", &format!(r#"{{"repo":"r","sql":"{sql}"}}"#));
    let rows = answer.get("result").and_then(|result| result.get("rows"));
    rows.map_or(answer.to_text(), |rows| rows.to_text())
}

#[test]
fn changes_made_while_the_daemon_was_stopped_reach_the_tables() {
    let mut home = home("bsl-stopped");
    home.configure(HEAD, &["r=bsl"]);
    let daemon = home.start_daemon();
    let port = home.start_serve(&[]);
    let client = Client::connect(port);
    let version = "SELECT config_version FROM metadata_modules";
    let names = "SELECT name FROM functions ORDER BY name";
    wait("данные 1С построены", || {
        (rows(&client, version) == r#"[["v1"]]"#).then_some(())
    });
    assert_eq!(rows(&client, names), r#"[["Вторая"],["Первая"]]"#);

    // `ConfigDumpInfo.xml` в индекс не входит: его правку видно только данным 1С.
    home.kill(daemon);
    let dump_info = format!("{}/r/ConfigDumpInfo.xml", home.dir);
    std::fs::write(&dump_info, versions("v2")).unwrap();
    home.start_daemon();
    wait("новая версия объекта", || {
        (rows(&client, version) == r#"[["v2"]]"#).then_some(())
    });
}

/// Строки `bsl_sql` позиционные: одинаковые значения в ответах на разные запросы — разные
/// факты, отсеивать их нельзя (#233).
#[test]
fn rows_of_another_query_are_not_elided() {
    let mut home = home("bsl-dedup");
    home.configure("[daemon]\nhttp_port = 0", &["r=bsl"]);
    home.start_daemon();
    let port = home.start_serve(&[]);
    let client = Client::connect(port);
    let ask = |arguments: &str| {
        let answer = client.call("bsl_sql", &format!(r#"{{"repo":"r",{arguments}}}"#));
        let rows = answer.get("result").and_then(|result| result.get("rows"));
        rows.map_or(answer.to_text(), |rows| rows.to_text())
    };
    let first = r#""sql":"SELECT COUNT(*) AS n FROM metadata_modules""#;
    wait("данные 1С построены", || {
        (ask(first) == "[[1]]").then_some(())
    });
    let other = r#""sql":"SELECT 1 AS n""#;
    assert_eq!(ask(other), "[[1]]", "другой запрос");
    let bound = r#""sql":"SELECT 1 AS n WHERE ?1 > 0""#;
    assert_eq!(ask(&format!(r#"{bound},"params":[1]"#)), "[[1]]");
    let rebound = ask(&format!(r#"{bound},"params":[2]"#));
    assert_eq!(rebound, "[[1]]", "другие параметры");
    // Повтор того же запроса отсеивается, предел на это не влияет.
    assert_eq!(ask(&format!(r#"{first},"limit":10"#)), "[]");
}

/// Без `[mcp].mass_mode_tools` вызов с `full_names` отвергается, поэтому и советовать
/// этот ключ нельзя.
#[test]
fn a_switched_off_parameter_is_not_offered() {
    let home = home("bsl-offered");
    let root = format!("{}/r", home.dir);
    let ask = |arguments: &str| {
        let done = home.run(&["call", "--path", &root, "get_object_structure", arguments]);
        text(&done.stdout).to_string()
    };
    assert!(home.run(&["index", &root]).status.success());
    let answer = ask(r#"{"full_name":"CommonModule.Цены","fullname":"x"}"#);
    assert!(answer.contains("Допустимые ключи"), "{answer}");
    assert!(!answer.contains("full_names"), "{answer}");
    let answer = ask(r#"{"full_name":"CommonModule.Цены","full_names":null}"#);
    assert!(answer.contains("не применены: full_names."), "{answer}");
}

#[test]
fn a_run_with_refusals_leaves_no_signature() {
    let home = home("bsl-refusals");
    let root = format!("{}/r", home.dir);
    assert!(home.run(&["index", &root]).status.success());
    let words = r#"{"choices":[{"message":{"role":"assistant","content":"слово"}}]}"#;
    let model = fake(
        "127.0.0.1",
        Box::leak(vec![(200, words), (401, "нет")].into_boxed_slice()),
    );
    let settings = format!(
        "[enrichment]\nenabled = true\nurl = \"http://127.0.0.1:{}/v1\"\nmodel = \"m\"\n",
        model.port
    );
    std::fs::write(format!("{}/daemon.toml", home.dir), settings).unwrap();
    let done = home.run(&["enrich", "--path", &root, "--reenrich"]);
    assert_eq!(
        text(&done.stdout),
        "enrichment: attempted=2, written=1, empty=0, failed=1\n"
    );
    let signature = format!("{root}/.code-index/enrichment.json");
    assert!(!std::path::Path::new(&signature).exists());
}
