//! Какие вызовы и модули задевает правка файла.

use ci_bsl_base::{MetadataModule, Procedure, SourceFile};
use ci_bsl_graph::affected::{Changes, State};

const BASE: &str = "CommonModules/Общий/Ext/Module.bsl";
const OWN: &str = "Extensions/Доп/CommonModules/Общий/Ext/Module.bsl";

/// Файл `path`, где вместо одной процедуры стала другая.
fn renamed(path: &str, from: &str, to: &str) -> Changes {
    let file = SourceFile {
        path: path.into(),
        exports: 1,
        ..SourceFile::default()
    };
    let row = |name: &str| {
        [Procedure {
            name: name.into(),
            is_exported: true,
            is_override: false,
        }]
    };
    let (was, is) = (row(from), row(to));
    let state = |procedures| State {
        file: &file,
        procedures,
    };
    let mut changes = Changes::default();
    changes.add(path, Some(state(&was)), Some(state(&is)));
    changes
}

/// Разбор 1С двухсимвольную `й` в имя не пускает, поэтому через всю программу это не проверить.
#[test]
fn a_method_is_known_in_any_form_and_case() {
    let (one, two) = ("Делай", "Делаи\u{306}");
    for (name, callee) in [(one, two), (two, one), (one, one), (two, two)] {
        let changes = renamed(BASE, "Иное", name);
        for call in [format!("М.{callee}"), callee.to_uppercase()] {
            assert!(changes.touches_call(call.as_str()), "{name:?} {call:?}");
        }
        assert!(changes.touches_call("М.Иное"));
        assert!(!changes.touches_call("М.Другое"));
    }
}

/// Сам перехватчик не менялся, и имени исходного метода в его вызовах нет: там
/// `ПродолжитьВызов`.
#[test]
fn an_extension_module_depends_on_its_base() {
    let module = |path: &str, area: Option<&str>| MetadataModule {
        full_name: "CommonModule.Общий".to_string(),
        code_path: Some(path.to_string()),
        extension_name: area.map(|area| area.to_string()),
        ..MetadataModule::default()
    };
    let modules = [module(BASE, None), module(OWN, Some("Extensions/Доп"))];
    let paired = |changes: &Changes, old: &[MetadataModule]| {
        let mut out: Vec<String> = changes.paired(&[], old, &modules).into_iter().collect();
        out.sort();
        out
    };
    let changes = renamed(BASE, "Иное", "Начать");
    assert_eq!(paired(&changes, &modules), [OWN]);
    let changes = renamed(OWN, "Иное", "Начать");
    assert!(paired(&changes, &modules).is_empty());
    // Основа появилась в метаданных, а файлы прежние.
    assert_eq!(paired(&Changes::default(), &modules[1..]), [OWN]);
}
