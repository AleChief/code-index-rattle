//! Время и память по частям: `measure ПАПКА`. Пишет `ПАПКА/.code-index/bsl.rattle`.

use ci_base::paths::{BSL_FILE, repo_file};
use ci_bsl_base::BslData;
use std::time::Instant;

/// Наибольший объём памяти процесса с начала работы, МиБ.
fn peak() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmHWM:") {
            let size: u64 = rest.trim().trim_end_matches(" kB").parse().unwrap();
            return size / 1024;
        }
    }
    0
}

/// Процессорное время процесса, мс: на занятой машине обычное время ничего не говорит.
fn cpu() -> u64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
    let fields: Vec<&str> = stat[stat.rfind(')').unwrap()..].split(' ').collect();
    // Поля 14 и 15 по счёту `proc(5)`, в сотых долях секунды.
    let ticks: u64 = fields[12].parse::<u64>().unwrap() + fields[13].parse::<u64>().unwrap();
    ticks * 10
}

fn timed<T>(what: &str, work: impl FnOnce() -> T) -> T {
    let (started, before) = (Instant::now(), cpu());
    let result = work();
    let (all, own) = (started.elapsed().as_millis(), cpu() - before);
    println!(
        "{what}: {all} мс, из них процессор {own} мс, пик {} МиБ",
        peak()
    );
    result
}

fn main() {
    let root = std::env::args().nth(1).unwrap();
    let options = ci_index::default_options();
    let index = timed("индекс", || {
        ci_index::build_index(&root, &options).unwrap()
    });
    println!(
        "файлов {}, выгрузка 1С: {}",
        index.files.len(),
        ci_bsl::is_configuration(&index)
    );

    let mut data = BslData::default();
    timed("объекты", || ci_bsl_meta::collect(&index, &mut data));
    timed("части объектов", || {
        ci_bsl_parts::collect(&index, &mut data)
    });
    timed("граф и обращения", || {
        ci_bsl_graph::collect(&index, &mut data)
    });
    let terms = timed("слова процедур", || {
        ci_bsl_graph::terms::procedure_terms(&index, &mut data)
    });
    timed("запись таблиц", || {
        ci_bsl_store::build(&data, &terms, &[0; 32], &[]).unwrap()
    });
    println!(
        "объектов {}, модулей {}, связей {}, рёбер графа {}, обращений {}",
        data.objects.len(),
        data.modules.len(),
        data.data_links.len(),
        data.call_graph.len(),
        data.code_usages.len()
    );
    drop(data);

    let file = repo_file(&index.root, BSL_FILE);
    let _ = std::fs::remove_file(&file);
    let mut built = timed("open без файла", || {
        ci_bsl::open(&index, &index.root).unwrap()
    });
    timed("save", || built.save(&index).unwrap());
    if let Ok(meta) = std::fs::metadata(&file) {
        println!("{BSL_FILE}: {} КиБ", meta.len() / 1024);
    }
    timed("save ещё раз", || built.save(&index).unwrap());
    timed("refreshed без изменений", || {
        assert!(built.refreshed(&index).unwrap().is_none())
    });
    let loaded = timed("open с файлом", || {
        ci_bsl::open(&index, &index.root).unwrap()
    });
    println!("прочитано из файла: {}", loaded.is_stored());
}
