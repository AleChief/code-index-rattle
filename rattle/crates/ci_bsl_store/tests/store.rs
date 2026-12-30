//! Файл `bsl.rattle`: сохранение, чтение по частям и порча.

mod common;

use ci_bsl_base::{BslData, CallGraphEdge, ExportedProc, ProcedureTerms};
use ci_bsl_store::{FORMAT_VERSION, Tables, build, fold, with_terms};
use common::{DIGEST, Folder, Random, load, put, rows, saved, sealed, side, words};

/// Слова от модели; испорченный файл — как пустой.
fn enriched(file: &str) -> Vec<ProcedureTerms> {
    Tables::enriched_in(file).unwrap_or_default()
}

#[test]
fn round_trip() {
    let folder = Folder::new();
    let file = folder.path("нет/такой/папки/bsl");
    for data in [rows::data(), BslData::default()] {
        for sides in [vec![], vec![side("a"), side("б")]] {
            let built = build(&data, &words(), &DIGEST, &sides).unwrap();
            assert!(built == data && !built.is_same(&file));
            built.save(&file).unwrap();
            let stored = Tables::open(&file).unwrap();
            stored.verify().unwrap();
            assert!(built.is_same(&file) && stored.is_same(&file));
            assert_eq!(stored.digest(), DIGEST);
            assert_eq!(stored.sides().unwrap(), sides);
            assert_eq!(stored.terms(), words());
            assert!(stored == data);
            let model: Vec<ProcedureTerms> = words()
                .into_iter()
                .filter(|row| row.signature.as_str() == "openai:m")
                .collect();
            assert_eq!(stored.enriched().unwrap(), model);
            assert_eq!(enriched(&file), model);
            assert_eq!(stored.count_of("call_graph"), data.call_graph.len());
            assert_eq!(stored.count_of("dcs_datasets"), data.dcs_datasets.len());
            assert_eq!(stored.problem(), None);
        }
    }
}

/// Те же данные — те же байты, и слова заменяются без остального.
#[test]
fn the_same_data_give_the_same_bytes() {
    let folder = Folder::new();
    let (one, two) = (folder.path("1"), folder.path("2"));
    let sides = [side("a")];
    let built = build(&rows::data(), &words(), &DIGEST, &sides).unwrap();
    built.save(&one).unwrap();
    let mut other = words();
    other[1].terms = "другое".into();
    let changed = with_terms(&Tables::open(&one).unwrap(), &sides, &other).unwrap();
    changed.save(&two).unwrap();
    assert!(changed == rows::data());
    assert_eq!(changed.terms(), other);
    assert!(std::fs::read(&one).unwrap() != std::fs::read(&two).unwrap());
    with_terms(&changed, &sides, &words())
        .unwrap()
        .save(&two)
        .unwrap();
    assert!(std::fs::read(&one).unwrap() == std::fs::read(&two).unwrap());
}

fn edge(random: &mut Random, kinds: &[&str]) -> CallGraphEdge {
    let callee = random.below(30);
    CallGraphEdge {
        caller_proc_key: format!("м{}::А", random.below(30)).as_str().into(),
        callee_proc_name: format!("Б{callee}").as_str().into(),
        callee_proc_key: if random.below(3) == 0 {
            None
        } else {
            Some(format!("м{}::Б{callee}", random.below(5)).as_str().into())
        },
        call_type: kinds[random.below(kinds.len())].into(),
    }
}

/// Списки против простого просмотра таблиц.
#[test]
fn lists_agree_with_a_scan() {
    let folder = Folder::new();
    let file = folder.path("bsl");
    let mut random = Random(3);
    for size in [0, 1, 50, 5_000] {
        let mut data = BslData::default();
        let mut terms = Vec::new();
        for number in 0..size {
            data.call_graph
                .push(edge(&mut random, &["direct", "direct", "subscription"]));
            data.exported_procs.push(ExportedProc {
                path: format!("п{}", random.below(9)).as_str().into(),
                name: ["Имя", "ИМЯ", "имя", "Другое", "ß"][random.below(5)].into(),
                kind: "function".into(),
                owner: None,
                folder: None,
            });
            terms.push(ProcedureTerms {
                proc_key: format!("к{number}").as_str().into(),
                terms: ["", "аб", "Заказ", "заказчик, склад", "İзаказ"][random.below(5)].into(),
                signature: "mech:v1".into(),
            });
        }
        build(&data, &terms, &DIGEST, &[])
            .unwrap()
            .save(&file)
            .unwrap();
        let tables = Tables::open(&file).unwrap();
        let direct = |edge: &&CallGraphEdge| edge.call_type.as_str() == "direct";
        for number in 0..31 {
            let key = format!("м{number}::А");
            let wanted: Vec<CallGraphEdge> = (data.call_graph.iter().filter(direct))
                .filter(|edge| edge.caller_proc_key.as_str() == key)
                .cloned()
                .collect();
            assert_eq!(tables.edges_from(&key), wanted);
            for module in 0..5 {
                let key = format!("м{module}::Б{number}");
                let wanted: Vec<CallGraphEdge> = (data.call_graph.iter().filter(direct))
                    .filter(|edge| {
                        edge.callee_proc_key
                            .as_ref()
                            .is_some_and(|known| known.as_str() == key)
                    })
                    .cloned()
                    .collect();
                assert_eq!(tables.edges_to(&key), wanted);
            }
        }
        for name in ["имя", "ИМЯ", "другое", "ß", "нет"] {
            let wanted: Vec<ExportedProc> = (data.exported_procs.iter())
                .filter(|row| row.name.as_str().to_lowercase() == name.to_lowercase())
                .cloned()
                .collect();
            assert_eq!(tables.exports(name), wanted);
        }
        let mut total = 0;
        for row in &terms {
            total += row.terms.as_str().chars().count().saturating_sub(2) as u64;
        }
        assert_eq!(tables.trigrams_count(), total);
        for trigram in ["зак", "чик", "İза", ", с", "ЗАК", "аб"] {
            let mut wanted = Vec::new();
            for (at, row) in terms.iter().enumerate() {
                let folded: String = row.terms.as_str().chars().map(fold).collect();
                if trigram.chars().count() == 3 && folded.contains(trigram) {
                    wanted.push(at);
                }
            }
            assert_eq!(tables.with_trigram(trigram), wanted, "{trigram}");
        }
        assert_eq!(tables.problem(), None);
    }
}

#[test]
fn every_truncation_is_rejected() {
    let folder = Folder::new();
    let file = folder.path("bsl");
    let (body, head) = saved(&file);
    let bytes = std::fs::read(&file).unwrap();
    assert!(bytes == sealed(&body, &head));
    for len in 0..bytes.len() {
        put(&file, &bytes[..len]);
        assert!(load(&file).is_err(), "длина {len}");
    }
    let mut longer = bytes.clone();
    longer.push(0);
    put(&file, &longer);
    assert!(load(&file).is_err());
    put(&file, &bytes);
    assert!(load(&file).unwrap().0 == rows::data());
}

#[test]
fn every_flipped_byte_is_rejected() {
    let folder = Folder::new();
    let file = folder.path("bsl");
    saved(&file);
    let bytes = std::fs::read(&file).unwrap();
    let mut random = Random(11);
    for at in 0..bytes.len() {
        let mut broken = bytes.clone();
        broken[at] ^= 1 + random.below(255) as u8;
        put(&file, &broken);
        // Последние 32 байта — отпечаток, он сверен вместе с концовкой.
        assert!(load(&file).is_err(), "байт {at}");
    }
}

/// Верные суммы над негодными данными: проверяется сам разбор.
#[test]
fn damage_under_valid_sums_never_panics() {
    let folder = Folder::new();
    let file = folder.path("bsl");
    let (body, head) = saved(&file);
    let mut random = Random(13);
    let (mut accepted, mut rejected) = (0, 0);
    for _ in 0..30_000 {
        let (mut body, mut head) = (body.clone(), head.clone());
        for _ in 0..1 + random.below(3) {
            // Оглавление короче данных, но портить его полезнее.
            let part = if random.below(2) == 0 {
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
        put(&file, &sealed(&body, &head));
        enriched(&file);
        match load(&file) {
            // Подмена буквы даёт другие, но целые данные.
            Ok((data, _)) => {
                accepted += 1;
                for (at, set) in data.dcs_datasets.iter().enumerate() {
                    assert!(set.parent.is_none_or(|parent| parent < at));
                }
            }
            Err(_) => rejected += 1,
        }
    }
    println!("принято {accepted}, отвергнуто {rejected}");
    assert!(accepted > 1000 && rejected > 1000);
}

#[test]
fn cause_is_named() {
    let folder = Folder::new();
    let file = folder.path("bsl");
    let (body, head) = saved(&file);
    let error = |bytes: &[u8]| {
        put(&file, bytes);
        load(&file).unwrap_err()
    };
    assert_eq!(error(b""), "файл оборван");
    assert_eq!(
        error(&sealed(b"CI-RATTL\x01\0\0\0", &head)),
        "это не файл данных 1С"
    );
    let mut other = body.clone();
    other[8..12].copy_from_slice(&(FORMAT_VERSION + 1).to_le_bytes());
    let wanted = format!("версия {}, а нужна {FORMAT_VERSION}", FORMAT_VERSION + 1);
    assert_eq!(error(&sealed(&other, &head)), wanted);
    let mut longer = head.clone();
    longer.push(0);
    assert_eq!(
        error(&sealed(&body, &longer)),
        "после оглавления есть лишнее"
    );
}

/// Предыдущий вид файла: в конце SHA-256 всего, что перед ним. Он не читается.
#[test]
fn the_old_file_is_not_read() {
    let folder = Folder::new();
    let file = folder.path("bsl");
    let mut old = b"CI-BSLDT\x02\0\0\0".to_vec();
    old.extend_from_slice(&[1; 500]);
    let hash = ci_base::hash::sha256(&old);
    old.extend_from_slice(&hash);
    put(&file, &old);
    assert!(Tables::open(&file).is_err());
    assert!(enriched(&file).is_empty());
}

#[test]
fn bad_references_are_rejected() {
    let folder = Folder::new();
    let file = folder.path("bsl");
    // Родитель не раньше самого набора: обход вверх мог бы не закончиться.
    for parent in [2, 3, u32::MAX as usize - 1] {
        let mut data = rows::data();
        data.dcs_datasets[2].parent = Some(parent);
        let tables = build(&data, &[], &DIGEST, &[]).unwrap();
        assert!(tables.dcs_datasets().is_empty());
        assert!(tables.problem().is_some());
    }
    for sides in [[side("б"), side("a")], [side("a"), side("a")]] {
        build(&rows::data(), &[], &DIGEST, &sides)
            .unwrap()
            .save(&file)
            .unwrap();
        assert!(Tables::open(&file).unwrap().sides().is_err());
    }
}

/// Один длинный текст, на который ссылается каждая строка таблицы.
#[test]
fn repeated_text_is_limited() {
    let mut data = rows::data();
    data.objects[0].full_name = "x".repeat(10_000);
    let row = data.objects[0].clone();
    data.objects = vec![row.clone(); 10];
    let tables = build(&data, &[], &DIGEST, &[]).unwrap();
    assert!(tables == data && tables.problem().is_none());
    data.objects = vec![row; 20_000];
    let tables = build(&data, &[], &DIGEST, &[]).unwrap();
    assert!(tables.objects().is_empty());
    let message = tables.problem().unwrap();
    assert!(message.contains("слишком велики"), "{message}");
}

#[test]
fn failed_save_leaves_nothing_behind() {
    let folder = Folder::new();
    // Переименовать поверх каталога нельзя.
    std::fs::create_dir_all(folder.root.join("dir/bsl/x")).unwrap();
    let tables = build(&rows::data(), &[], &DIGEST, &[]).unwrap();
    assert!(tables.save(&folder.path("dir/bsl")).is_err());
    let mut names = Vec::new();
    for item in std::fs::read_dir(folder.root.join("dir")).unwrap() {
        names.push(item.unwrap().file_name());
    }
    assert_eq!(names, ["bsl"]);
}

/// Читатель видит только целые файлы, пока несколько потоков пишут, а открытый раньше файл
/// остаётся прежним.
#[test]
fn readers_never_see_a_partial_file() {
    let folder = Folder::new();
    let file = folder.path("bsl");
    saved(&file);
    let first = Tables::open(&file).unwrap();
    let mut writers = Vec::new();
    for number in 0..3 {
        let file = file.clone();
        writers.push(std::thread::spawn(move || {
            for round in 0..40 {
                let mut data = rows::data();
                data.objects[0].name = "x".repeat(number * 40_000 + round);
                build(&data, &[], &DIGEST, &[])
                    .unwrap()
                    .save(&file)
                    .unwrap();
            }
        }));
    }
    while writers.iter().any(|writer| !writer.is_finished()) {
        load(&file).unwrap();
    }
    for writer in writers {
        writer.join().unwrap();
    }
    assert!(first == rows::data() && first.problem().is_none());
}

/// Таблицы другой версии не годятся, а слова от модели годятся — но только из целого файла.
#[test]
fn enriched_words_outlive_the_version() {
    let folder = Folder::new();
    let file = folder.path("bsl");
    let (mut body, head) = saved(&file);
    let kept = enriched(&file);
    assert_eq!(kept.len(), 2);
    body[8..12].copy_from_slice(&(FORMAT_VERSION + 1).to_le_bytes());
    let mut bytes = sealed(&body, &head);
    put(&file, &bytes);
    assert!(Tables::open(&file).is_err());
    assert_eq!(enriched(&file), kept);
    bytes[20] ^= 1;
    put(&file, &bytes);
    assert!(enriched(&file).is_empty());
    // В прежних версиях слова лежали иначе.
    body[8..12].copy_from_slice(&2u32.to_le_bytes());
    put(&file, &sealed(&body, &head));
    assert!(enriched(&file).is_empty());
    assert!(enriched(&folder.path("нет")).is_empty());
}
