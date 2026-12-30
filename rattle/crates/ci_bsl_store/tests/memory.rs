//! Память при чтении испорченного файла. Один тест на процесс: `VmPeak` общий.

mod common;

use common::{Folder, Random, load, put, saved, sealed};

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
    let file = folder.path("bsl");
    let (body, head) = saved(&file);
    load(&file).unwrap();
    let before = peak();
    let mut random = Random(17);
    // Числа до 2^63 на месте каждого байта оглавления и в случайных местах данных.
    for round in 0..6000 {
        let mut huge = vec![0xFF; 1 + random.below(9)];
        huge.push(0x7F);
        let is_head = round < head.len() || random.below(2) == 0;
        let part = if is_head { &head } else { &body };
        let at = if round < head.len() {
            round
        } else {
            random.below(part.len())
        };
        let mut broken = part[..at].to_vec();
        broken.extend_from_slice(&huge);
        broken.extend_from_slice(&part[at + random.below(2)..]);
        if is_head {
            put(&file, &sealed(&body, &broken));
        } else {
            put(&file, &sealed(&broken, &head));
        }
        let _ = load(&file);
    }
    let grown = peak() - before;
    println!("прирост {grown} КиБ");
    assert!(grown < 16 * 1024, "прирост {grown} КиБ");
}
