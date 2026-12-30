//! Слова процедур от модели: замена, хранение и переиндексация по правилам оригинала.

use ci_base::index::Index;
use ci_base::paths::{BSL_FILE, repo_file};
use ci_bsl::{Bsl, ProcedureTerms};
use ci_tools::Limits;
use common::{Folder, MODULE, Random, args, open, same, sample_text};
use std::collections::BTreeMap;

mod common;

const MODEL: &str = "openai:m";

fn refresh(index: Index) -> Index {
    ci_index::refresh(index, &ci_index::default_options())
        .unwrap()
        .0
}

fn found(index: &Index, bsl: &Bsl, query: &str) -> usize {
    let args = args(&format!("{{\"query\":\"{query}\",\"limit\":200}}"));
    let reply = ci_bsl::call("r", index, bsl, "search_terms", &args, &Limits::standard());
    reply.unwrap().text.matches("\"proc_key\"").count()
}

/// Прежние слова, где у процедуры `key` — слова от модели.
fn enrich(bsl: &Bsl, key: &str, terms: &str) -> Bsl {
    let row = ProcedureTerms {
        proc_key: key.into(),
        terms: terms.into(),
        signature: MODEL.into(),
    };
    let mut all = bsl.terms().to_vec();
    match all.iter_mut().find(|row| row.proc_key.as_str() == key) {
        Some(place) => *place = row,
        None => all.push(row),
    }
    bsl.with_terms(&all).unwrap()
}

fn key(name: &str) -> String {
    format!("{MODULE}::{name}")
}

/// Подпись и слова процедуры.
fn row(bsl: &Bsl, name: &str) -> Option<(String, String)> {
    let key = key(name);
    let row = bsl
        .terms()
        .iter()
        .find(|row| row.proc_key.as_str() == key)?;
    Some((row.signature.to_string(), row.terms.to_string()))
}

fn enriched_sample() -> (Folder, Index, Bsl) {
    let folder = Folder::sample();
    let index = folder.index();
    let bsl = open(&index, &index.root);
    let bsl = enrich(&bsl, &key("ProcessOrder"), "провести заказ");
    let bsl = enrich(&bsl, &key("SaveOrder"), "записать заказ");
    (folder, index, bsl)
}

#[test]
fn only_the_words_change() {
    let folder = Folder::sample();
    let index = folder.index();
    let old = open(&index, &index.root);
    let new = enrich(&old, &key("ProcessOrder"), "провести заказ");
    assert_eq!(found(&index, &old, "провести"), 0);
    assert_eq!(found(&index, &new, "провести"), 1);
    assert_eq!(found(&index, &old, "process"), 1);
    assert_eq!(found(&index, &new, "process"), 0);
    assert_eq!(new.terms().len(), old.terms().len());
    assert!(same(&old, &new));
    assert!(new.refreshed(&index).unwrap().is_none());
}

#[test]
fn words_are_stored() {
    let (folder, index, mut bsl) = enriched_sample();
    bsl.save(&index).unwrap();
    let loaded = open(&index, &index.root);
    assert!(loaded.is_stored());
    assert_eq!(loaded.terms(), bsl.terms());
    assert_eq!(found(&index, &loaded, "заказ"), 2);

    // Замена слов переписывает и файл, который уже сохранён.
    let mut other = enrich(&loaded, &key("SaveOrder"), "сохранить");
    other.save(&index).unwrap();
    assert_eq!(open(&index, &index.root).terms(), other.terms());
    drop(folder);
}

/// Так же ведёт себя `bsl-indexer index` с такими строками в `procedure_enrichment`.
#[test]
fn reindexing_replaces_only_counted_words() {
    let (folder, index, bsl) = enriched_sample();
    let model = |terms: &str| Some((MODEL.to_string(), terms.to_string()));
    let counted = |bsl: &Bsl, name: &str| row(bsl, name).is_some_and(|row| row.0 == "mech:v1");

    // Файл изменён: слова от модели прежние, у новой процедуры — посчитанные.
    let text = sample_text(MODULE);
    let more = format!("{text}\n// Печать\nПроцедура Напечатать()\nКонецПроцедуры\n");
    folder.write(MODULE, more.as_bytes());
    let index = refresh(index);
    let bsl = bsl.refreshed(&index).unwrap().unwrap();
    assert_eq!(row(&bsl, "ProcessOrder"), model("провести заказ"));
    assert!(counted(&bsl, "OnOrderWrite") && counted(&bsl, "Напечатать"));

    // Процедура переименована: слова прежнего имени уходят.
    folder.write(MODULE, text.replace("SaveOrder", "KeepOrder").as_bytes());
    let index = refresh(index);
    let bsl = bsl.refreshed(&index).unwrap().unwrap();
    assert_eq!(row(&bsl, "ProcessOrder"), model("провести заказ"));
    assert!(counted(&bsl, "KeepOrder") && row(&bsl, "Напечатать").is_none());
    assert!(row(&bsl, "SaveOrder").is_none());

    // Файл удалён и вернулся: слова от модели ушли вместе с ним.
    folder.remove(MODULE);
    let index = refresh(index);
    let bsl = bsl.refreshed(&index).unwrap().unwrap();
    assert!(row(&bsl, "OnOrderWrite").is_none());
    assert!(row(&bsl, "ProcessOrder").is_none());
    folder.write(MODULE, text.as_bytes());
    let index = refresh(index);
    let bsl = bsl.refreshed(&index).unwrap().unwrap();
    assert!(counted(&bsl, "SaveOrder") && counted(&bsl, "OnOrderWrite"));
}

/// Данные построены заново при открытии, а слова взяты из прежнего файла.
#[test]
fn words_outlive_unfit_data() {
    let (folder, index, mut bsl) = enriched_sample();
    bsl.save(&index).unwrap();
    let file = repo_file(&index.root, BSL_FILE);

    let text = sample_text(MODULE).replace("SaveOrder", "KeepOrder");
    folder.write(MODULE, text.as_bytes());
    let changed = folder.index();
    let opened = open(&changed, &changed.root);
    assert!(!opened.is_stored());
    // Слова переименованной процедуры не переходят.
    assert_eq!(found(&changed, &opened, "заказ"), 1);

    let bytes = common::forged(&file, |body, _| body[8] += 1);
    std::fs::write(&file, &bytes).unwrap();
    let opened = open(&changed, &changed.root);
    assert!(!opened.is_stored());
    assert_eq!(found(&changed, &opened, "заказ"), 1);
}

/// Индекс отстал от диска: данные хранить нельзя, а слова потерять нельзя.
#[test]
fn words_are_stored_without_data() {
    let folder = Folder::sample();
    let index = folder.index();
    folder.write(
        MODULE,
        sample_text(MODULE).replace("Save", "Keep").as_bytes(),
    );
    let mut stale = open(&index, &index.root);
    let file = repo_file(&index.root, BSL_FILE);
    stale.save(&index).unwrap();
    assert!(!std::path::Path::new(&file).exists());

    let mut bsl = enrich(&stale, &key("ProcessOrder"), "провести заказ");
    bsl.save(&index).unwrap();
    assert_eq!(ci_bsl_store::Tables::enriched_in(&file).unwrap().len(), 1);
    let index = refresh(index);
    let mut opened = open(&index, &index.root);
    assert!(!opened.is_stored());
    assert!(opened.data() == &ci_bsl::build(&index));
    assert_eq!(found(&index, &opened, "провести"), 1);
    opened.save(&index).unwrap();
    assert!(open(&index, &index.root).is_stored());
    assert_eq!(ci_bsl_store::Tables::enriched_in(&file).unwrap().len(), 1);
}

fn is_alive(index: &Index, key: &str) -> bool {
    let (path, name) = key.rsplit_once("::").unwrap();
    index.find(path).is_some_and(|at| {
        let rows = index.rows(at);
        rows.functions.iter().any(|row| row.name.as_str() == name)
    })
}

/// Случайные правки, обогащения и перезапуски против простой модели: посчитанные слова
/// всегда свежие, слова от модели — последние записанные.
#[test]
fn random_edits_keep_the_rule() {
    let names = ["ProcessOrder", "SaveOrder", "OnOrderWrite", "Нет"];
    let mut restarts = 0;
    for seed in 1..=20 {
        let mut random = Random(seed * 6151);
        let folder = Folder::sample();
        let mut index = folder.index();
        let mut bsl = open(&index, &index.root);
        let mut model: BTreeMap<String, String> = BTreeMap::new();
        for step in 0..15 {
            match random.below(6) {
                0 | 1 => {
                    let key = key(names[random.below(names.len())]);
                    let terms = format!("слово{step}");
                    // `enrich` спрашивает слова только о процедурах, которые есть.
                    if is_alive(&index, &key) {
                        bsl = enrich(&bsl, &key, &terms);
                        model.insert(key, terms);
                    }
                }
                2 => {
                    let from = names[random.below(names.len())];
                    let text = sample_text(MODULE).replace(from, "Другая");
                    folder.write(MODULE, text.as_bytes());
                }
                3 => drop(std::fs::remove_file(folder.root.join(MODULE))),
                4 => folder.write(&format!("A{step}.md"), b"x"),
                _ => {
                    bsl.save(&index).unwrap();
                    index = folder.index();
                    bsl = open(&index, &index.root);
                    restarts += 1;
                }
            }
            index = refresh(index);
            if let Some(new) = bsl.refreshed(&index).unwrap() {
                bsl = new;
            }
            // Слова пропавшей процедуры уходят вместе с ней.
            model.retain(|key, _| is_alive(&index, key));
            let mut expected: BTreeMap<String, String> = BTreeMap::new();
            for row in ci_bsl_graph::terms::procedure_terms(&index, &mut bsl.data().to_data()) {
                expected.insert(row.proc_key.to_string(), row.terms.to_string());
            }
            for (key, terms) in &model {
                expected.insert(key.clone(), terms.clone());
            }
            let mut real: BTreeMap<String, String> = BTreeMap::new();
            for row in bsl.terms() {
                assert_eq!(
                    row.signature.as_str() == MODEL,
                    model.contains_key(row.proc_key.as_str())
                );
                real.insert(row.proc_key.to_string(), row.terms.to_string());
            }
            assert_eq!(real, expected, "семя {seed}, шаг {step}");
            assert_eq!(real.len(), bsl.terms().len(), "семя {seed}, шаг {step}");
            assert_eq!(found(&index, &bsl, "слово"), model.len());
        }
    }
    assert!(restarts > 20);
}

/// Файл записал `enrich` в другом процессе, а эти данные уже прочитаны.
#[test]
fn words_of_another_process_are_taken_without_its_old_data() {
    let (folder, index, bsl) = enriched_sample();
    let model = |terms: &str| Some((MODEL.to_string(), terms.to_string()));
    let mut first = enrich(&bsl, &key("SaveOrder"), "первое");
    first.save(&index).unwrap();
    let reader = open(&index, &index.root);
    assert!(reader.with_new_words(&index).unwrap().is_none());

    // Состояние то же: данные дальше читаются из нового файла.
    let mut second = enrich(&reader, &key("SaveOrder"), "второе");
    second.save(&index).unwrap();
    let taken = reader.with_new_words(&index).unwrap().unwrap();
    assert!(taken.is_stored() && same(&taken, &reader));
    assert_eq!(row(&taken, "SaveOrder"), model("второе"));
    assert_eq!(row(&taken, "ProcessOrder"), model("провести заказ"));

    // Читатель увидел правку, а в файле состояние до неё.
    let text = sample_text(MODULE);
    let more = format!("{text}\n// Печать\nПроцедура Напечатать()\nКонецПроцедуры\n");
    folder.write(MODULE, more.as_bytes());
    let changed = refresh(index.clone());
    let newer = taken.refreshed(&changed).unwrap().unwrap();
    let mut third = enrich(&second, &key("SaveOrder"), "третье");
    third.save(&index).unwrap();
    let taken = newer.with_new_words(&changed).unwrap().unwrap();
    assert!(same(&taken, &newer) && !same(&taken, &third));
    assert_eq!(row(&taken, "SaveOrder"), model("третье"));
    assert!(row(&taken, "Напечатать").is_some());
    assert!(taken.refreshed(&changed).unwrap().is_none());
    assert!(taken.with_new_words(&changed).unwrap().is_none());
}

#[test]
fn words_missing_in_the_file_of_another_process_are_kept() {
    let (folder, index, reader) = enriched_sample();
    let model = |terms: &str| Some((MODEL.to_string(), terms.to_string()));
    let file = repo_file(&index.root, BSL_FILE);
    let fresh = Folder::sample();
    let mut other = enrich(
        &open(&index, &fresh.index().root),
        &key("SaveOrder"),
        "чужое",
    );
    other.save(&index).unwrap();
    let taken = reader.with_new_words(&index).unwrap().unwrap();
    assert!(same(&taken, &reader));
    assert_eq!(row(&taken, "SaveOrder"), model("чужое"));
    assert_eq!(row(&taken, "ProcessOrder"), model("провести заказ"));

    // Файл, который не читается или пропал, прежних данных не портит.
    std::fs::write(&file, b"garbage").unwrap();
    assert!(taken.with_new_words(&index).unwrap().is_none());
    std::fs::remove_file(&file).unwrap();
    assert!(taken.with_new_words(&index).unwrap().is_none());
    drop(folder);
}

/// Тест оригинала `index_removed_configuration.rs`: без `Configuration.xml` объектов нет, а слова
/// модели о живом файле остаются.
#[test]
fn metadata_goes_away_with_the_configuration_file() {
    const CODE: &str = "CommonModules/Alpha/Ext/Module.bsl";
    let folder = Folder::new();
    folder.write(CODE, "Процедура Run() Экспорт\nКонецПроцедуры\n".as_bytes());
    folder.write(
        "Configuration.xml",
        b"<MetaDataObject><Configuration><ChildObjects><CommonModule>Alpha</CommonModule>\
          <Catalog>Goods</Catalog></ChildObjects></Configuration></MetaDataObject>",
    );
    let index = folder.index();
    let bsl = open(&index, &index.root);
    let mut bsl = enrich(&bsl, &format!("{CODE}::Run"), "слова модели");
    bsl.save(&index).unwrap();
    assert_eq!(bsl.data().to_data().objects.len(), 2);

    folder.remove("Configuration.xml");
    let index = refresh(index);
    let renewed = bsl.refreshed(&index).unwrap().unwrap();
    for bsl in [renewed, open(&index, &index.root)] {
        assert_eq!(bsl.data().to_data().objects.len(), 0);
        assert_eq!(bsl.terms().len(), 1);
        assert_eq!(bsl.terms()[0].signature.as_str(), MODEL);
    }
}
