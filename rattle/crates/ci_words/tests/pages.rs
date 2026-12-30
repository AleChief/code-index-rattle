//! Страницы: любой участок читается, любая порча видна.

mod common;

use ci_words::pages::{PageWriter, Pages};
use common::{Random, print};

fn sample(random: &mut Random, size: usize) -> Vec<u8> {
    (0..size).map(|_| random.next() as u8).collect()
}

fn stored(data: &[u8], head: &[u8]) -> Vec<u8> {
    let mut pages = PageWriter::to_memory();
    let mut at = 0;
    while at < data.len() {
        let end = (at + 777).min(data.len());
        assert_eq!(pages.position(), at as u64);
        pages.put(&data[at..end]).unwrap();
        at = end;
    }
    pages.finish(head, print).unwrap().1
}

#[test]
fn every_range_reads_back() {
    let mut random = Random(1);
    for size in [0, 1, 7, 4087, 4088, 4089, 8176, 30_000] {
        let data = sample(&mut random, size);
        let pages = Pages::from_memory(stored(&data, b"head")).unwrap();
        pages.verify().unwrap();
        assert_eq!(pages.head().unwrap(), b"head");
        assert_eq!(pages.len(), size as u64 + 4);
        for _ in 0..500 {
            let start = random.below(size + 1);
            let len = random.below(size - start + 1);
            assert_eq!(
                pages.read(start as u64, len).unwrap(),
                data[start..start + len]
            );
        }
        assert!(pages.read(size as u64, 5).is_err());
        assert!(pages.read(u64::MAX, 1).is_err());
        assert!(pages.read(1, usize::MAX).is_err());
    }
}

#[test]
fn a_file_reads_as_memory_does() {
    let data = sample(&mut Random(2), 3_000_000);
    let path = std::env::temp_dir().join(format!("ci_words-{}", std::process::id()));
    let file = std::fs::File::create(&path).unwrap();
    let mut pages = PageWriter::to_file(file);
    pages.put(&data).unwrap();
    pages.finish(b"head", print).unwrap();
    assert!(std::fs::read(&path).unwrap() == stored(&data, b"head"));
    let pages = Pages::from_file(std::fs::File::open(&path).unwrap()).unwrap();
    // Открытый файл читается и после удаления.
    std::fs::remove_file(&path).unwrap();
    assert!(pages.read(0, data.len()).unwrap() == data);
}

fn is_damaged(bytes: Vec<u8>) -> bool {
    match Pages::from_memory(bytes) {
        Ok(pages) => pages.verify().is_err(),
        Err(_) => true,
    }
}

#[test]
fn every_damage_is_seen() {
    let mut random = Random(3);
    let bytes = stored(&sample(&mut random, 9000), b"head");
    for at in 0..bytes.len() {
        let mut broken = bytes.clone();
        broken[at] ^= 1 + random.below(255) as u8;
        assert!(is_damaged(broken), "байт {at}");
    }
    for len in 0..bytes.len() {
        assert!(is_damaged(bytes[..len].to_vec()), "длина {len}");
    }
    // Переставленные страницы.
    let mut swapped = bytes[4096..8192].to_vec();
    swapped.extend_from_slice(&bytes[..4096]);
    swapped.extend_from_slice(&bytes[8192..]);
    assert!(is_damaged(swapped));
}
