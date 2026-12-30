//! Файл изменений рядом с `bsl.rattle`: те же ответы, что у файла, записанного целиком.

mod common;

use ci_base::hash::sha256;
use ci_bsl_base::{
    BslData, CallGraphEdge, CodeUsage, DirectEdgeFile, ExportedProc, ProcedureTerms,
};
use ci_bsl_store::{Patch, Row, Side, Tables, build, changes_file};
use ci_words::pages::{PageWriter, Pages};
use common::{DIGEST, Folder, Random, load, put, rows, side, words};

/// Слова от модели; испорченный файл — как пустой.
fn enriched(file: &str) -> Vec<ProcedureTerms> {
    Tables::enriched_in(file).unwrap_or_default()
}

const NEW: [u8; 32] = [8; 32];

fn edge(random: &mut Random) -> CallGraphEdge {
    let callee = random.below(40);
    CallGraphEdge {
        caller_proc_key: format!("м{}::А", random.below(40)).as_str().into(),
        callee_proc_name: format!("Б{callee}").as_str().into(),
        callee_proc_key: match random.below(3) {
            0 => None,
            module => Some(format!("м{module}::Б{callee}").as_str().into()),
        },
        call_type: ["direct", "direct", "platform"][random.below(3)].into(),
    }
}

fn export(random: &mut Random) -> ExportedProc {
    ExportedProc {
        path: format!("п{}", random.below(9)).as_str().into(),
        name: ["Имя", "ИМЯ", "имя", "Другое", "ß"][random.below(5)].into(),
        kind: "common".into(),
        owner: None,
        folder: None,
    }
}

fn direct(random: &mut Random) -> DirectEdgeFile {
    DirectEdgeFile {
        source_file: format!("ф{}", random.below(5)).as_str().into(),
        caller: format!("А{}", random.below(9)).as_str().into(),
        callee: format!("Б{}", random.below(9)).as_str().into(),
    }
}

fn term(random: &mut Random) -> ProcedureTerms {
    ProcedureTerms {
        proc_key: format!("к{}", random.below(1_000_000)).as_str().into(),
        terms: ["", "аб", "Заказ", "заказчик, склад", "İзаказ"][random.below(5)].into(),
        signature: "mech:v1".into(),
    }
}

/// Заменяет в `rows` несколько участков и повторяет это в `patch`. `is_large` — почти все.
fn splice<T: Row + Clone + PartialEq>(
    patch: &mut Patch,
    rows: &mut Vec<T>,
    random: &mut Random,
    is_large: bool,
    make: fn(&mut Random) -> T,
) {
    let mut out = Vec::new();
    let mut at = 0;
    while at < rows.len() {
        let rest = rows.len() - at;
        let kept = random.below(if is_large { 5 } else { 400 }).min(rest);
        patch.keep::<T>(at, kept);
        out.extend_from_slice(&rows[at..at + kept]);
        at += kept;
        let gone = random.below(6).min(rows.len() - at);
        // Часть «новых» строк — прежние: так бывает при пересчёте файла.
        let mut new = rows[at..at + random.below(gone + 1)].to_vec();
        for _ in 0..random.below(4) {
            new.insert(random.below(new.len() + 1), make(random));
        }
        patch.put(at, gone, new.clone()).unwrap();
        out.append(&mut new);
        at += gone;
    }
    if random.below(3) == 0 {
        let new = vec![make(random)];
        patch.put(at, 0, new.clone()).unwrap();
        out.push(new[0].clone());
    }
    *rows = out;
}

fn bytes(tables: &Tables, folder: &Folder) -> Vec<u8> {
    let file = folder.path("целиком");
    let _ = std::fs::remove_file(&file);
    tables.save(&file).unwrap();
    assert!(!std::path::Path::new(&changes_file(&file)).exists());
    std::fs::read(&file).unwrap()
}

fn same(new: &Tables, whole: &Tables, about: &str) {
    for number in 0..40 {
        let caller = format!("м{number}::А");
        assert_eq!(
            new.edges_from(&caller),
            whole.edges_from(&caller),
            "{about}"
        );
        for module in 1..3 {
            let key = format!("м{module}::Б{number}");
            assert_eq!(new.edges_to(&key), whole.edges_to(&key), "{about}");
        }
    }
    for name in ["имя", "другое", "ß", "нет"] {
        assert_eq!(new.exports(name), whole.exports(name), "{about}");
    }
    assert_eq!(new.trigrams_count(), whole.trigrams_count(), "{about}");
    let mut reader = new.terms_reader();
    for trigram in ["зак", "чик", "İза", ", с", "аб"] {
        let found = new.with_trigram(trigram);
        assert_eq!(found, whole.with_trigram(trigram), "{about}: {trigram}");
        for number in found {
            assert_eq!(reader.row(number), whole.terms()[number], "{about}");
            assert_eq!(reader.terms(number), whole.terms()[number].terms.as_str());
        }
    }
    assert!(new.sorted_direct_edges() == whole.sorted_direct_edges());
    assert_eq!(new.problem(), None, "{about}");
}

/// Цепочки правок против построения целиком.
#[test]
fn chains_agree_with_a_whole_build() {
    let folder = Folder::new();
    let file = folder.path("bsl");
    let mut small = 0;
    for seed in 1..=8 {
        let mut random = Random(seed * 31);
        let mut data = rows::data();
        let mut terms = Vec::new();
        for _ in 0..random.below(1500) {
            data.call_graph.push(edge(&mut random));
            data.exported_procs.push(export(&mut random));
            data.direct_edge_files.push(direct(&mut random));
            terms.push(term(&mut random));
        }
        let mut tables = build(&data, &terms, &DIGEST, &[]).unwrap();
        for step in 0..10 {
            let about = format!("семя {seed}, шаг {step}");
            let sides: Vec<Side> = if step % 2 == 0 {
                vec![side("a")]
            } else {
                Vec::new()
            };
            let digest = [step as u8; 32];
            let next = {
                let mut patch = Patch::new(&tables);
                let is_large = random.below(6) == 0;
                keep_rest(&mut patch, &tables);
                splice(
                    &mut patch,
                    &mut data.call_graph,
                    &mut random,
                    is_large,
                    edge,
                );
                splice(
                    &mut patch,
                    &mut data.exported_procs,
                    &mut random,
                    is_large,
                    export,
                );
                splice(
                    &mut patch,
                    &mut data.direct_edge_files,
                    &mut random,
                    is_large,
                    direct,
                );
                splice(&mut patch, &mut terms, &mut random, is_large, term);
                patch.finish(&digest, &sides).unwrap()
            };
            let whole = build(&data, &terms, &digest, &sides).unwrap();
            assert!(next == data, "{about}");
            assert_eq!(next.terms(), terms, "{about}");
            same(&next, &whole, &about);
            assert!(
                bytes(&next.whole().unwrap(), &folder) == bytes(&whole, &folder),
                "{about}"
            );
            tables = next;
            if random.below(3) > 0 {
                tables.save(&file).unwrap();
                assert!(tables.is_same(&file), "{about}");
                small += usize::from(std::path::Path::new(&changes_file(&file)).exists());
                tables = Tables::open(&file).unwrap();
                tables.verify().unwrap();
                assert!(tables.is_same(&file) && tables == data, "{about}");
                assert_eq!(tables.digest(), digest);
                assert_eq!(tables.sides().unwrap(), sides);
                same(&tables, &whole, &about);
            }
        }
    }
    assert!(small > 10, "{small}");
}

/// Таблицы, которых правка не касается.
fn keep_rest(patch: &mut Patch, tables: &Tables) {
    fn keep<T: Row>(patch: &mut Patch, tables: &Tables) {
        patch.keep::<T>(0, tables.count::<T>());
    }
    keep::<ci_bsl_base::MetadataModule>(patch, tables);
    keep::<ci_bsl_base::MetadataObject>(patch, tables);
    keep::<ci_bsl_base::ConfigManifest>(patch, tables);
    keep::<ci_bsl_base::DataLink>(patch, tables);
    keep::<ci_bsl_base::MetadataParseIssue>(patch, tables);
    keep::<ci_bsl_base::MetadataForm>(patch, tables);
    keep::<ci_bsl_base::EventSubscription>(patch, tables);
    keep::<ci_bsl_base::SubscriptionDefinedType>(patch, tables);
    keep::<ci_bsl_base::RoleRight>(patch, tables);
    keep::<ci_bsl_base::RoleRightsFlags>(patch, tables);
    keep::<ci_bsl_base::RoleRightsDetail>(patch, tables);
    keep::<ci_bsl_base::DcsSchema>(patch, tables);
    keep::<ci_bsl_base::DcsDataset>(patch, tables);
    keep::<ci_bsl_base::ModuleVariableUser>(patch, tables);
    keep::<CodeUsage>(patch, tables);
    keep::<ci_bsl_base::SourceFile>(patch, tables);
    keep::<ci_bsl_base::Procedure>(patch, tables);
}

/// Основа и изменения к ней: новая строка в начале графа и замена слов.
fn changed(file: &str) -> BslData {
    let mut data = rows::data();
    let mut random = Random(17);
    for _ in 0..30 {
        data.call_graph.push(edge(&mut random));
    }
    let mut terms = words();
    for _ in 0..12 {
        terms.push(term(&mut random));
    }
    build(&data, &terms, &DIGEST, &[])
        .unwrap()
        .save(file)
        .unwrap();
    let base = Tables::open(file).unwrap();
    let mut patch = Patch::new(&base);
    keep_rest(&mut patch, &base);
    patch.keep::<ExportedProc>(0, base.count::<ExportedProc>());
    patch.keep::<DirectEdgeFile>(0, base.count::<DirectEdgeFile>());
    let new = vec![edge(&mut random), edge(&mut random)];
    patch.put(0, 1, new.clone()).unwrap();
    patch.keep::<CallGraphEdge>(1, data.call_graph.len() - 1);
    patch.keep::<ProcedureTerms>(0, 10);
    patch.put(10, 1, vec![term(&mut random)]).unwrap();
    patch.keep::<ProcedureTerms>(11, terms.len() - 11);
    let tables = patch.finish(&NEW, &[side("a"), side("б")]).unwrap();
    tables.save(file).unwrap();
    data.call_graph.splice(0..1, new);
    assert!(tables == data);
    data
}

/// Негодные изменения отбрасываются, а основа остаётся: данные старее, и это видно.
#[test]
fn damaged_changes_leave_the_base() {
    let folder = Folder::new();
    let file = folder.path("bsl");
    let data = changed(&file);
    let changes = changes_file(&file);
    let bytes = std::fs::read(&changes).unwrap();
    let mut random = Random(19);
    let state = || {
        let digest = Tables::open(&file).unwrap().digest();
        (digest, load(&file))
    };
    assert_eq!(state().0, NEW);
    assert!(state().1.unwrap().0 == data);
    for at in 0..bytes.len() {
        let mut broken = bytes.clone();
        if at % 2 == 0 {
            broken.truncate(at);
        } else {
            broken[at] ^= 1 + random.below(255) as u8;
        }
        put(&changes, &broken);
        let (digest, loaded) = state();
        // Испорченная страница данных видна не сразу, а при чтении.
        assert!(digest == DIGEST || loaded.is_err(), "байт {at}");
    }
    // Слова от модели переживают и это.
    assert_eq!(enriched(&file).len(), 2);
    put(&changes, &bytes);
    assert_eq!(state().0, NEW);

    // Та же основа, записанная с другим содержимым.
    build(&rows::data(), &[], &DIGEST, &[])
        .unwrap()
        .save(&file)
        .unwrap();
    assert!(!std::path::Path::new(&changes).exists());
    put(&changes, &bytes);
    assert_eq!(state().0, DIGEST);
    assert!(state().1.unwrap().0 == rows::data());
}

/// Верные суммы над негодными изменениями: проверяется сам разбор.
#[test]
fn damage_under_valid_sums_never_panics() {
    let folder = Folder::new();
    let file = folder.path("bsl");
    changed(&file);
    let changes = changes_file(&file);
    let pages = Pages::from_file(std::fs::File::open(&changes).unwrap()).unwrap();
    let head = pages.head().unwrap();
    let body = pages.read(0, pages.len() as usize - head.len()).unwrap();
    let mut random = Random(23);
    let (mut accepted, mut ignored, mut rejected) = (0, 0, 0);
    for _ in 0..8_000 {
        let (mut body, mut head) = (body.clone(), head.clone());
        for _ in 0..1 + random.below(3) {
            let part = if random.below(3) == 0 {
                &mut body
            } else {
                &mut head
            };
            let at = random.below(part.len());
            match random.below(4) {
                0 => part[at] = random.next() as u8,
                1 => part[at] = [0, 1, 0x7F, 0x80, 0xFF][random.below(5)],
                2 => part.insert(at, random.next() as u8),
                _ => drop(part.remove(at)),
            }
        }
        let mut pages = PageWriter::to_memory();
        pages.put(&body).unwrap();
        put(&changes, &pages.finish(&head, sha256).unwrap().1);
        let digest = Tables::open(&file).unwrap().digest();
        match load(&file) {
            Ok(_) if digest == DIGEST => ignored += 1,
            Ok((data, _)) => {
                accepted += 1;
                for (at, set) in data.dcs_datasets.iter().enumerate() {
                    assert!(set.parent.is_none_or(|parent| parent < at));
                }
            }
            Err(_) => rejected += 1,
        }
    }
    println!("принято {accepted}, отброшено {ignored}, отвергнуто {rejected}");
    assert!(accepted > 200 && ignored > 200 && rejected > 50);
}
