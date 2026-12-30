//! Доказанное сопоставление (`ci_proved::units` по вариантам маски) отвечает так же, как прежний НКА
//! с приёмами `globset` для простых шаблонов, на случайных масках и путях.

use ci_match::{Glob, GlobSet};

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[(self.next() % items.len() as u64) as usize]
    }
}

const PIECES: &[&str] = &[
    "a",
    "b",
    ".",
    "/",
    "*",
    "?",
    "**",
    "**/",
    "/**",
    "/**/",
    "[ab]",
    "[!a]",
    "[a-c]",
    "ж",
    "{a,b}",
    "{,a}",
    "{a/**,*.b}",
    "{**/a,b}",
    "x",
    "\\*",
];
const PATH_PIECES: &[&str] = &[
    "a", "b", ".", "/", "ж", "x", "ab", ".b", "a/", "/a", "*", "c",
];

#[test]
fn same_as_program() {
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    let mut checked = 0;
    for _ in 0..40_000 {
        let mut pattern = String::new();
        for _ in 0..(random.next() % 6) {
            pattern.push_str(random.pick(PIECES));
        }
        let Ok(glob) = Glob::new(&pattern) else {
            continue;
        };
        let mut set = GlobSet::new();
        set.add(glob.clone());
        for _ in 0..12 {
            let mut path = String::new();
            for _ in 0..(random.next() % 7) {
                path.push_str(random.pick(PATH_PIECES));
            }
            assert_eq!(
                glob.is_match(&path),
                glob.is_match_by_program(&path),
                "{pattern:?} на {path:?}"
            );
            checked += 1;
        }
    }
    assert!(checked > 300_000, "сверок {checked}");
}

#[test]
fn many_variants_use_program() {
    let pattern = "{a,b}".repeat(8);
    let glob = Glob::new(&pattern).unwrap();
    assert!(glob.is_match("abababab"));
    assert!(!glob.is_match("abababa"));
}
