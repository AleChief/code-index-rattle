//! Обновлённые данные обязаны совпадать с построенными заново, а лишней сборки быть не должно.

use ci_base::index::Index;
use ci_base::paths::{BSL_FILE, repo_file};
use ci_bsl::{Bsl, build};
use ci_tools::Limits;
use common::{DUMP_INFO, FILES, Folder, MODULE, RIGHTS, Random, args, open, same, sample_text};

mod common;

fn refresh(index: Index) -> Index {
    ci_index::refresh(index, &ci_index::default_options())
        .unwrap()
        .0
}

/// Ответы, для которых нужны и таблицы, и номера файлов в индексе.
fn answers(index: &Index, bsl: &Bsl) -> Vec<String> {
    let mut out = Vec::new();
    for (name, text) in [
        ("get_callers", "{\"function_name\":\"ProcessOrder\"}"),
        ("get_callers", "{\"function_name\":\"OnOrderWrite\"}"),
        ("get_callees", "{\"function_name\":\"BeforeWrite\"}"),
        ("find_references", "{\"object\":\"Catalog.Customer\"}"),
        (
            "get_object_profile",
            "{\"full_name\":\"Document.SalesOrder\"}",
        ),
        ("search_terms", "{\"query\":\"order\"}"),
        (
            "find_path_bsl",
            "{\"from\":\"BeforeWrite\",\"to\":\"SaveOrder\"}",
        ),
    ] {
        let reply = ci_bsl::call("r", index, bsl, name, &args(text), &Limits::standard());
        let mut text = reply.unwrap().text;
        // Время построения индекса у сравниваемых ответов разное.
        while let Some(at) = text.find("\"indexed_at\":\"20") {
            text.replace_range(at..at + "\"indexed_at\":\"2026-12-24T00:00:00Z\"".len(), "");
        }
        out.push(text);
    }
    out
}

/// Проверяет, что правка замечена, и возвращает новое состояние.
fn changed(folder: &Folder, index: Index, bsl: &Bsl, about: &str) -> (Index, Bsl) {
    let index = refresh(index);
    let new = match bsl.refreshed(&index).unwrap() {
        Some(new) => new,
        None => panic!("не замечено: {about}"),
    };
    assert!(new.data() == &build(&index), "{about}");
    assert!(new.data() == &build(&folder.index()), "{about}");
    assert!(new.refreshed(&index).unwrap().is_none(), "{about}");
    (index, new)
}

#[test]
fn unrelated_files_do_not_rebuild() {
    let folder = Folder::sample();
    let index = folder.index();
    let bsl = open(&index, &index.root);
    assert!(bsl.refreshed(&index).unwrap().is_none());

    folder.write("README.md", "# Другой\n".as_bytes());
    let index = refresh(index);
    assert!(bsl.refreshed(&index).unwrap().is_none());

    // Новый файл в начале списка сдвигает номера остальных, но данные от них не зависят.
    folder.write("A.md", b"x");
    folder.write("data.json", b"{}");
    let index = refresh(index);
    assert!(bsl.refreshed(&index).unwrap().is_none());
    assert_eq!(
        answers(&index, &bsl),
        answers(&index, &open(&index, &index.root))
    );
    folder.remove("A.md");
    let index = refresh(index);
    assert!(bsl.refreshed(&index).unwrap().is_none());

    // Время изменилось, содержимое — нет.
    for (name, _) in FILES {
        folder.date(name, 1_600_000_555);
    }
    let index = refresh(index);
    assert!(bsl.refreshed(&index).unwrap().is_none());
}

#[test]
fn related_files_rebuild() {
    let folder = Folder::sample();
    let index = folder.index();
    let bsl = open(&index, &index.root);

    folder.write(
        MODULE,
        "Процедура SaveOrder() Экспорт\nКонецПроцедуры\n".as_bytes(),
    );
    let (index, bsl) = changed(&folder, index, &bsl, "модуль");
    // Граф вызовов общий для всех языков.
    folder.write(
        "tools/build.py",
        b"def build():\n    other()\n\ndef other():\n    pass\n",
    );
    let (index, bsl) = changed(&folder, index, &bsl, "другой язык");
    folder.remove("Catalogs/Customer.xml");
    let (index, bsl) = changed(&folder, index, &bsl, "удалённый объект");
    folder.write(
        "Reports/New.xml",
        sample_text("Catalogs/Customer.xml")
            .replace("Catalog", "Report")
            .as_bytes(),
    );
    let (index, bsl) = changed(&folder, index, &bsl, "новый объект");

    // Этих файлов в индексе нет.
    folder.write(
        DUMP_INFO,
        sample_text(DUMP_INFO).replace("aa11", "bb22").as_bytes(),
    );
    assert!(refresh(index.clone()).file(DUMP_INFO).is_none());
    let (index, bsl) = changed(&folder, index, &bsl, "версии объектов");
    assert!(
        bsl.modules()
            .iter()
            .any(|row| row.config_version.as_deref() == Some("bb22"))
    );
    let text = sample_text("Catalogs/Customer.xml").replace("Customer", "Big");
    let long = format!("{text}<!--{}-->", "x".repeat(2_000_000));
    folder.write("Catalogs/Big.xml", long.as_bytes());
    assert!(refresh(index.clone()).file("Catalogs/Big.xml").is_none());
    let (index, bsl) = changed(&folder, index, &bsl, "большой файл");
    folder.write("Catalogs/Big.xml", long.replace("Boss", "Main").as_bytes());
    let (index, bsl) = changed(&folder, index, &bsl, "правка большого файла");
    folder.write("CommonTemplates/Sales/Ext/Template.bin", b"\0\x01");
    let (index, bsl) = changed(&folder, index, &bsl, "двоичный макет");
    folder.write("CommonTemplates/Sales/Ext/Template.bin", b"\0\x01\x02");
    changed(&folder, index, &bsl, "правка двоичного макета");
}

/// Опись, оборванная на любом месте: объекты и модули остаются, пропадают только версии, а причина
/// записана рядом с остальными ошибками чтения XML. Обновление даёт то же, что и построение с нуля.
#[test]
fn torn_dump_info_is_reported_and_removes_nothing() {
    let full = sample_text(DUMP_INFO).replace("</ConfigVersions>", "\n</ConfigVersions>\n");
    let folder = Folder::sample();
    let index = folder.index();
    let bsl = open(&index, &index.root);
    let objects = bsl.data().objects().to_vec();
    let modules = bsl.modules().len();
    assert!(
        !objects.is_empty()
            && !bsl.data().manifest().is_empty()
            && bsl.data().parse_issues().is_empty()
    );
    let mut state = (index, bsl);
    let last = full.rfind("</Conf").unwrap();
    for (about, text) in [
        ("между тегами", &full[..full.find('\n').unwrap()]),
        ("посреди тега", &full[..full.len() / 2]),
        ("не закрыт корень", &full[..last]),
        ("пустой файл", ""),
    ] {
        folder.write(DUMP_INFO, text.as_bytes());
        state = changed(&folder, state.0, &state.1, about);
        let bsl = &state.1;
        assert!(bsl.data().objects().to_vec() == objects, "{about}");
        assert_eq!(bsl.modules().len(), modules, "{about}");
        assert!(bsl.data().manifest().is_empty(), "{about}");
        let issues = bsl.data().parse_issues();
        assert_eq!(issues.len(), 1, "{about}");
        assert_eq!(
            (issues[0].path.as_str(), issues[0].layer.as_str()),
            (DUMP_INFO, "manifest")
        );
    }
    folder.write(DUMP_INFO, full.as_bytes());
    let (_, bsl) = changed(&folder, state.0, &state.1, "опись снова целая");
    assert!(bsl.data().parse_issues().is_empty() && !bsl.data().manifest().is_empty());
}

#[test]
fn excluded_by_pattern_files_still_count() {
    let folder = Folder::sample();
    let config = "{\"exclude_file_patterns\":[\"**/Rights.xml\"]}";
    folder.write(".code-index/config.json", config.as_bytes());
    let index = folder.index();
    assert!(index.file(RIGHTS).is_none());
    let bsl = open(&index, &index.root);
    assert_eq!(bsl.data().role_rights().len(), 1);
    folder.write(
        RIGHTS,
        sample_text(RIGHTS).replace("Read", "Posting").as_bytes(),
    );
    changed(&folder, index, &bsl, "исключённый шаблоном файл");
}

#[test]
fn stored_data_are_used_until_something_changes() {
    let folder = Folder::sample();
    let index = folder.index();
    let file = repo_file(&index.root, BSL_FILE);
    let mut built = open(&index, &index.root);
    assert!(!built.is_stored() && !std::path::Path::new(&file).exists());
    built.save(&index).unwrap();
    assert!(built.is_stored());
    let bytes = std::fs::read(&file).unwrap();

    let loaded = open(&index, &index.root);
    assert!(loaded.is_stored());
    assert!(same(&loaded, &built));
    assert_eq!(answers(&index, &loaded), answers(&index, &built));
    assert!(loaded.refreshed(&index).unwrap().is_none());

    // Отпечаток не совпал: данные строятся заново, а файл остаётся прежним.
    folder.write(
        DUMP_INFO,
        sample_text(DUMP_INFO).replace("aa11", "cc33").as_bytes(),
    );
    let mut newer = open(&index, &index.root);
    assert!(!newer.is_stored());
    assert!(newer.data() == &build(&index) && !same(&newer, &built));
    assert_eq!(std::fs::read(&file).unwrap(), bytes);
    newer.save(&index).unwrap();
    assert!(open(&index, &index.root).is_stored());
}

#[test]
fn unfit_file_is_replaced() {
    let folder = Folder::sample();
    let index = folder.index();
    let mut built = open(&index, &index.root);
    let file = repo_file(&index.root, BSL_FILE);
    built.save(&index).unwrap();
    let bytes = std::fs::read(&file).unwrap();
    let mut flipped = bytes.clone();
    flipped[bytes.len() / 2] ^= 1;
    let old = common::forged(&file, |body, _| body[8] ^= 1);
    // Сумма верна, но данные не разбираются.
    let unreadable = common::forged(&file, |_, head| head.push(0));
    for broken in [
        &bytes[..100],
        &flipped[..],
        &old[..],
        &unreadable[..],
        b"SQLite format 3\0",
    ] {
        // Прежний файл остаётся у `built`: он читает его по мере надобности.
        std::fs::remove_file(&file).unwrap();
        std::fs::write(&file, broken).unwrap();
        let mut bsl = open(&index, &index.root);
        assert!(!bsl.is_stored() && same(&bsl, &built));
        bsl.save(&index).unwrap();
        assert!(open(&index, &index.root).is_stored());
    }
    // Файл пропал или его подменили, пока сервер работал.
    std::fs::remove_file(&file).unwrap();
    built.save(&index).unwrap();
    assert!(open(&index, &index.root).is_stored());
    // Второй раз то же самое не пишется.
    let before = std::fs::metadata(&file).unwrap().modified().unwrap();
    built.save(&index).unwrap();
    assert_eq!(
        std::fs::metadata(&file).unwrap().modified().unwrap(),
        before
    );
}

/// Файл изменился после обновления индекса: код старый, выгрузка новая.
#[test]
fn mixture_of_two_states_is_not_stored() {
    let folder = Folder::sample();
    let index = folder.index();
    folder.write(
        MODULE,
        "Процедура Другая() Экспорт\nКонецПроцедуры\n".as_bytes(),
    );
    let mut bsl = open(&index, &index.root);
    bsl.save(&index).unwrap();
    assert!(!bsl.is_stored() && !std::path::Path::new(&repo_file(&index.root, BSL_FILE)).exists());
    // Пока индекс прежний, строить заново незачем.
    assert!(bsl.refreshed(&index).unwrap().is_none());
    let (index, mut bsl) = changed(&folder, index, &bsl, "индекс догнал диск");
    bsl.save(&index).unwrap();
    assert!(open(&index, &index.root).is_stored());

    // То же содержимое с новым временем: отпечаток прежний, но данные были смесью.
    folder.date(MODULE, 1_700_000_000);
    folder.write(DUMP_INFO, b"<ConfigDumpInfo/>");
    let mixed = open(&index, &index.root);
    let index = refresh(index);
    let mut settled = mixed.refreshed(&index).unwrap().unwrap();
    settled.save(&index).unwrap();
    assert!(settled.is_stored() && settled.data() == &build(&index));
}

const EXTRA: [&str; 6] = [
    "Roles/Manager/Ext/Rights.bin",
    "CommonTemplates/Sales/Ext/Template.bin",
    "CommonTemplates/Sales/Ext/Template.txt",
    "Catalogs/Customer/Ext/ManagerModule.bsl",
    "Extensions/EF_X/Configuration.xml",
    "a/readme.txt",
];

const DIRS: [&str; 5] = [
    "Catalogs",
    "Documents/SalesOrder",
    "Roles",
    "CommonTemplates",
    "Старое",
];

const CONFIGS: [&str; 5] = [
    "{}",
    "{\"exclude_dirs\":[\"CommonTemplates\",\"Ext\"]}",
    "{\"exclude_dirs\":[\"Roles\"]}",
    "{\"exclude_file_patterns\":[\"**/Template.xml\"]}",
    "{\"max_file_size\":300}",
];

const WORDS: [(&str, &str); 7] = [
    ("Customer", "Product"),
    ("Product", "Customer"),
    ("ProcessOrder", "SaveOrder"),
    ("Read", "Update"),
    ("aa11", "dd44"),
    ("Экспорт", ""),
    ("true", "false"),
];

/// Одна случайная правка.
fn edit(folder: &Folder, random: &mut Random, date: &mut u64) {
    let (name, original) = FILES[random.below(FILES.len())];
    let path = folder.root.join(name);
    *date += 1;
    match random.below(12) {
        0..=3 => {
            if let Ok(text) = std::fs::read_to_string(&path) {
                let (from, to) = WORDS[random.below(WORDS.len())];
                folder.write(name, text.replace(from, to).as_bytes());
            }
        }
        4..=6 => folder.write(name, original.as_bytes()),
        7 => drop(std::fs::remove_file(&path)),
        8 => {
            let name = EXTRA[random.below(EXTRA.len())];
            folder.write(
                name,
                format!("Процедура А{}()\nКонецПроцедуры", random.below(3)).as_bytes(),
            );
        }
        9 => {
            let from = folder.root.join(DIRS[random.below(DIRS.len())]);
            let _ = std::fs::rename(from, folder.root.join(DIRS[random.below(DIRS.len())]));
        }
        10 => {
            let config = CONFIGS[random.below(CONFIGS.len())];
            // Настройки, прочитанные наполовину, — ошибка обновления индекса.
            folder.replace(".code-index/config.json", config.as_bytes());
        }
        _ => {
            if path.is_file() {
                folder.date(name, *date);
            }
        }
    }
}

#[test]
fn random_edits_give_the_same_as_a_rebuild() {
    let (mut kept, mut rebuilt, mut needless, mut loaded) = (0, 0, 0, 0);
    for seed in 1..=20 {
        let mut random = Random(seed * 7919);
        let folder = Folder::sample();
        let mut date = 1_000_000_000;
        let mut index = folder.index();
        let mut bsl = open(&index, &index.root);
        for step in 0..12 {
            for _ in 0..random.below(4) {
                edit(&folder, &mut random, &mut date);
            }
            index = refresh(index);
            let about = format!("семя {seed}, шаг {step}");
            match bsl.refreshed(&index).unwrap() {
                None => kept += 1,
                Some(new) => {
                    rebuilt += 1;
                    needless += usize::from(same(&new, &bsl));
                    bsl = new;
                }
            }
            assert!(bsl.data() == &build(&index), "{about}");
            let fresh = open(&folder.index(), &index.root);
            assert!(same(&bsl, &fresh), "{about}");
            assert!(
                answers(&index, &bsl) == answers(&folder.index(), &fresh),
                "{about}"
            );
            loaded += usize::from(fresh.is_stored());
            if random.below(3) == 0 {
                bsl.save(&index).unwrap();
                assert!(open(&index, &index.root).is_stored(), "{about}");
            }
        }
    }
    println!(
        "прежние {kept}, сборок {rebuilt}, из них с тем же итогом {needless}, прочитано из \
         файла {loaded}"
    );
    assert!(kept > 50 && rebuilt > 50 && loaded > 30);
}

/// Файлы меняются прямо во время сборки: это не ошибка, а итог сходится.
#[test]
fn edits_during_a_build_settle() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let folder = Arc::new(Folder::sample());
    let stop = Arc::new(AtomicBool::new(false));
    let (editing, stopped) = (folder.clone(), stop.clone());
    let editor = std::thread::spawn(move || {
        let mut random = Random(5);
        let mut date = 1_000_000_000;
        while !stopped.load(Ordering::Relaxed) {
            edit(&editing, &mut random, &mut date);
        }
    });
    let mut index = folder.index();
    let mut bsl = open(&index, &index.root);
    for _ in 0..60 {
        index = refresh(index);
        if let Some(new) = bsl.refreshed(&index).unwrap() {
            bsl = new;
        }
        bsl.save(&index).unwrap();
    }
    stop.store(true, Ordering::Relaxed);
    editor.join().unwrap();
    index = refresh(index);
    if let Some(new) = bsl.refreshed(&index).unwrap() {
        bsl = new;
    }
    assert!(bsl.data() == &build(&index));
    bsl.save(&index).unwrap();
    let fresh = folder.index();
    assert!(open(&fresh, &fresh.root).data() == &build(&fresh));
}

const TEMPLATE: &str = "CommonTemplates/Sales/Ext/Template.xml";

/// Меняет `name` и проверяет, что правка заметна и без обхода папки, и при обновлении.
fn edited(
    folder: &Folder,
    index: Index,
    bsl: &Bsl,
    name: &str,
    text: Option<&str>,
) -> (Index, Bsl) {
    assert!(!bsl.outside(&index).is_changed(), "{name}");
    match text {
        Some(text) => folder.write(name, text.as_bytes()),
        None => folder.remove(name),
    }
    assert!(bsl.outside(&index).is_changed(), "{name}");
    let (index, new) = changed(folder, index, bsl, name);
    assert!(!same(&new, bsl), "{name}");
    assert!(!new.outside(&index).is_changed(), "{name}");
    (index, new)
}

/// Путь к файлу разбор берёт из описаний, поэтому читает и в исключённых папках, и по
/// ссылкам на папки.
#[test]
fn places_beyond_the_walk_count() {
    let excluded = "{\"exclude_dirs\":[\"CommonTemplates\"]}";
    for link in [None, Some("CommonTemplates"), Some("CommonTemplates/Sales")] {
        let folder = Folder::sample();
        let other = Folder::new();
        match link {
            None => folder.write(".code-index/config.json", excluded.as_bytes()),
            Some(name) => {
                let (from, to) = (folder.path(name), other.path("папка"));
                std::fs::rename(&from, &to).unwrap();
                std::os::unix::fs::symlink(&to, &from).unwrap();
            }
        }
        let index = folder.index();
        assert!(index.file(TEMPLATE).is_none());
        let mut bsl = open(&index, &index.root);
        assert_eq!(bsl.data().dcs_schemas().len(), 1);
        bsl.save(&index).unwrap();
        let bsl = open(&index, &index.root);
        assert!(bsl.is_stored(), "{link:?}");

        let text = sample_text(TEMPLATE);
        let other_text = text.replace("Orders", "Sales!");
        let (index, bsl) = edited(&folder, index, &bsl, TEMPLATE, Some(&other_text));
        let (index, bsl) = edited(&folder, index, &bsl, TEMPLATE, None);
        let (index, bsl) = edited(&folder, index, &bsl, TEMPLATE, Some(text));
        // Двоичный макет читается, только если текстового нет.
        let bin = "CommonTemplates/Sales/Ext/Template.bin";
        folder.write(bin, b"\0");
        let index = refresh(index);
        let bsl = bsl.refreshed(&index).unwrap().unwrap_or(bsl);
        assert!(bsl.data() == &build(&index));
    }
}

/// Имя объекта может совпасть со встроенным исключением.
#[test]
fn objects_named_like_excluded_folders_count() {
    let folder = Folder::sample();
    let configuration = sample_text("Configuration.xml")
        .replace(
            "<Catalog>Customer<",
            "<Catalog>target</Catalog><Catalog>Customer<",
        )
        .replace(">Sales<", ">out<");
    folder.write("Configuration.xml", configuration.as_bytes());
    let catalog = sample_text("Catalogs/Customer.xml").replace("Customer", "target");
    folder.write("Catalogs/target.xml", catalog.as_bytes());
    let predefined = "Catalogs/target/Ext/Predefined.xml";
    let item = "<PredefinedData><Item id=\"a\"><Name>One</Name></Item></PredefinedData>";
    folder.write(predefined, item.as_bytes());
    let template = "CommonTemplates/out/Ext/Template.xml";
    folder.write(template, sample_text(TEMPLATE).as_bytes());
    let index = folder.index();
    assert!(index.file(template).is_none() && index.file(predefined).is_none());
    let bsl = open(&index, &index.root);
    let text = sample_text(TEMPLATE).replace("Orders", "Sales!");
    let (index, bsl) = edited(&folder, index, &bsl, template, Some(&text));
    let text = item.replace("One", "Two");
    edited(&folder, index, &bsl, predefined, Some(&text));
}

/// Схема в файле с чужим расширением читается целиком, а от прочего нужен только размер.
#[test]
fn far_end_of_a_template_counts_if_it_is_text() {
    let bin = "CommonTemplates/Sales/Ext/Template.bin";
    let padding = format!("<!--{}-->", "я".repeat(70_000));
    let schema = sample_text(TEMPLATE).replace("<dataSet ", &format!("{padding}<dataSet "));
    let folder = Folder::sample();
    folder.remove(TEMPLATE);
    folder.write(bin, schema.as_bytes());
    let index = folder.index();
    let bsl = open(&index, &index.root);
    assert_eq!(bsl.data().dcs_schemas().len(), 1);
    folder.write(bin, schema.replace("Orders", "Sales!").as_bytes());
    let (index, bsl) = changed(&folder, index, &bsl, "конец схемы");

    let mut bytes = vec![0xFFu8; 100_000];
    folder.write(bin, &bytes);
    let (index, bsl) = changed(&folder, index, &bsl, "двоичный макет");
    bytes[99_999] = 0;
    folder.write(bin, &bytes);
    let index = refresh(index);
    assert!(bsl.refreshed(&index).unwrap().is_none());
}

/// Объекты проекта EDT перечисляются по папкам, и исключённые из обхода туда входят.
#[test]
fn excluded_folders_of_an_edt_project_count() {
    let folder = Folder::new();
    folder.write(
        ".code-index/config.json",
        b"{\"exclude_dirs\":[\"Catalogs\",\"Secret\"]}",
    );
    let object = |kind: &str, dir: &str, name: &str, target: &str| {
        let text = format!(
            "<mdclass:{kind} xmlns:mdclass=\"http://g5.1c.ru/v8/dt/metadata/mdclass\">\
             <name>{name}</name><attributes><name>A</name><type><types>{target}</types></type>\
             </attributes></mdclass:{kind}>"
        );
        folder.write(&format!("src/{dir}/{name}/{name}.mdo"), text.as_bytes());
    };
    object("Configuration", "", "Configuration", "Number");
    object("Catalog", "Catalogs", "One", "Number");
    object("Document", "Documents", "Order", "CatalogRef.One");
    let index = folder.index();
    let bsl = open(&index, &index.root);
    assert_eq!(bsl.data().objects().len(), 2);
    object("Catalog", "Catalogs", "One", "CatalogRef.One");
    let (index, bsl) = changed(&folder, index, &bsl, "правка объекта");
    object("Catalog", "Catalogs", "Two", "CatalogRef.One");
    let (index, bsl) = changed(&folder, index, &bsl, "новый объект в исключённой папке");
    assert_eq!(bsl.data().objects().len(), 3);
    object("Document", "Documents", "Secret", "CatalogRef.One");
    let (index, bsl) = changed(&folder, index, &bsl, "новая исключённая папка");
    assert_eq!(bsl.data().objects().len(), 4);
    std::fs::remove_dir_all(folder.root.join("src/Catalogs")).unwrap();
    let (_, bsl) = changed(&folder, index, &bsl, "исключённая папка пропала");
    assert_eq!(bsl.data().objects().len(), 2);
}

/// Чужие папки из исключений сверка не читает.
#[test]
fn unrelated_excluded_folders_do_not_matter() {
    let folder = Folder::sample();
    let index = folder.index();
    let bsl = open(&index, &index.root);
    folder.write("node_modules/Catalogs/Customer.xml", b"<x/>");
    folder.write("target/Configuration.xml", b"<x/>");
    let index = refresh(index);
    assert!(bsl.refreshed(&index).unwrap().is_none());
    assert!(!bsl.outside(&index).is_changed());
}

fn paid_words(bsl: &Bsl) -> Vec<ci_bsl::ProcedureTerms> {
    let mut row = bsl.terms()[0].clone();
    row.signature = "openai:m".into();
    row.terms = "провести заказ".into();
    vec![row]
}

/// Слова от модели не читаются: файл с ними остаётся, а таблицы из него не берутся.
#[test]
fn unreadable_words_are_not_deleted() {
    let folder = Folder::sample();
    let index = folder.index();
    let built = open(&index, &index.root);
    let file = repo_file(&index.root, BSL_FILE);
    let mut enriched = built.with_terms(&paid_words(&built)).unwrap();
    enriched.save(&index).unwrap();
    assert!(open(&index, &index.root).is_stored());

    // Раздел слов идёт сразу за подписью и версией. Сначала портится страница, потом при
    // верных суммах сам раздел: таблицы и отпечаток тогда целы.
    let mut spoiled = std::fs::read(&file).unwrap();
    spoiled[12] ^= 0xFF;
    let forged = common::forged(&file, |body, _| body[12] ^= 0xFF);
    for bytes in [spoiled, forged, b"garbage".to_vec()] {
        std::fs::remove_file(&file).unwrap();
        std::fs::write(&file, &bytes).unwrap();
        let before = ci_bsl_store::Tables::enriched_in(&file);
        ci_bsl::forget(&index.root).unwrap();
        match before {
            Ok(words) => assert!(ci_bsl_store::Tables::enriched_in(&file).unwrap() == words),
            Err(_) => assert!(std::fs::read(&file).unwrap() == bytes),
        }
        let bsl = open(&index, &index.root);
        assert!(!bsl.is_stored() && same(&bsl, &built));
    }
    std::fs::remove_file(&file).unwrap();
    assert!(ci_bsl_store::Tables::enriched_in(&file).unwrap().is_empty());
    ci_bsl::forget(&index.root).unwrap();
}

/// Данные, в которых ошибка, не лечатся открытием: отпечаток файлов прежний.
#[test]
fn forgotten_data_are_built_from_scratch() {
    let folder = Folder::sample();
    let index = folder.index();
    let mut built = open(&index, &index.root);
    built.save(&index).unwrap();
    let file = repo_file(&index.root, BSL_FILE);
    for words in [vec![], paid_words(&built)] {
        let stored = ci_bsl_store::Tables::open(&file).unwrap();
        let empty = ci_bsl_base::BslData::default();
        let digest = stored.digest();
        let sides = stored.sides().unwrap();
        let wrong = ci_bsl_store::build(&empty, &words, &digest, &sides).unwrap();
        wrong.save(&file).unwrap();
        assert!(!same(&open(&index, &index.root), &built));

        ci_bsl::forget(&index.root).unwrap();
        ci_bsl::forget(&index.root).unwrap();
        let mut bsl = open(&index, &index.root);
        assert!(!bsl.is_stored() && same(&bsl, &built));
        assert!(bsl.data().enriched().unwrap() == words);
        bsl.save(&index).unwrap();
    }
}
