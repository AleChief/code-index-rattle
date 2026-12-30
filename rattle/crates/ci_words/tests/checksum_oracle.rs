//! Доказанная сумма `ci_proved::checksum` совпадает с прежней (слова через `chunks_exact`, хвост сдвигами):
//! уже записанные файлы индекса читаются как раньше.

const PRIME: u64 = 0x9E37_79B9_7F4A_7C15;

fn before(bytes: &[u8], seed: u64) -> u64 {
    let mut sum = (seed ^ bytes.len() as u64).wrapping_mul(PRIME);
    let mut words = bytes.chunks_exact(8);
    for word in &mut words {
        let word = u64::from_le_bytes([
            word[0], word[1], word[2], word[3], word[4], word[5], word[6], word[7],
        ]);
        sum = (sum ^ word).wrapping_mul(PRIME);
        sum ^= sum >> 32;
    }
    let mut last = 0u64;
    for byte in words.remainder() {
        last = (last << 8) | *byte as u64;
    }
    sum = (sum ^ last).wrapping_mul(PRIME);
    sum ^ (sum >> 32)
}

#[test]
fn same_as_before() {
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for round in 0..20_000 {
        let len = (next() % 300) as usize;
        let bytes: Vec<u8> = (0..len).map(|_| next() as u8).collect();
        let seed = if round % 3 == 0 { round } else { next() };
        assert_eq!(
            ci_proved::checksum(&bytes, seed),
            before(&bytes, seed),
            "длина {len}"
        );
    }
    assert_eq!(ci_proved::checksum(&[], 0), before(&[], 0));
    let page = vec![0xA5u8; 4088];
    assert_eq!(ci_proved::checksum(&page, 7), before(&page, 7));
}

#[test]
fn one_byte_changes_sum() {
    let page: Vec<u8> = (0..4088u32).map(|i| (i * 31 % 251) as u8).collect();
    let sum = ci_proved::checksum(&page, 3);
    for at in (0..page.len()).step_by(97) {
        let mut other = page.clone();
        other[at] ^= 1 << (at % 8);
        assert_ne!(ci_proved::checksum(&other, 3), sum, "место {at}");
    }
}
