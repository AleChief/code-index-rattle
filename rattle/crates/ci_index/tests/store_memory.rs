//! Память при чтении испорченного файла. Один тест на процесс: `VmPeak` общий.

use ci_base::segment::{Names, Texts};
use ci_index::{load, save};
use common::{Folder, Random};
use sample::{index, put, respoil};

mod common;
#[path = "common/sample.rs"]
mod sample;

/// Наибольший объём адресного пространства, КиБ: видна и нетронутая память.
fn peak() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmPeak:") {
            return rest.trim().trim_end_matches(" kB").parse().unwrap();
        }
    }
    panic!("нет VmPeak");
}

#[test]
fn huge_lengths_do_not_allocate() {
    let folder = Folder::new();
    let file = folder.path("index");
    save(&index(), &file).unwrap();
    let bytes = std::fs::read(&file).unwrap();
    load(&file).unwrap();
    let before = peak();
    let mut random = Random(17);
    // Числа до 2^63 на месте каждого байта и в случайных местах.
    for round in 0..6000 {
        let broken = respoil(&bytes, &mut |data| {
            let at = 12
                + if round < data.len() - 12 {
                    round
                } else {
                    random.below(data.len() - 12)
                };
            let mut huge = vec![0xFF; 1 + random.below(8)];
            huge.push(0x7F);
            let tail = data.split_off(at);
            data.extend_from_slice(&huge);
            data.extend_from_slice(&tail[random.below(2)..]);
        });
        put(&file, &broken);
        if let Ok(index) = load(&file) {
            for at in 0..index.files.len() {
                let _ = index.entry(at);
            }
            index.select(Names::Callees, "", &|_| true);
            index.matches(Texts::Functions, &["тест".to_string()], true);
        }
    }
    let grown = peak() - before;
    println!("прирост {grown} КиБ");
    assert!(grown < 16 * 1024, "прирост {grown} КиБ");
}
