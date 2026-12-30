//! Общее для тестов: случайные числа и слова.

#![allow(dead_code)]

pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(0x5851_F42D_4C95_7F2D)
            .wrapping_add(0x1405_7B7E_F767_814F);
        self.0 >> 33
    }

    pub fn below(&mut self, limit: usize) -> usize {
        self.next() as usize % limit
    }

    /// Строка из символов, на которых ошибаются нормализация, регистр и токенайзер.
    pub fn text(&mut self, longest: usize) -> String {
        const PARTS: [&str; 34] = [
            "а",
            "Б",
            "й",
            "и\u{306}",
            "Ё",
            "е\u{308}",
            "a",
            "B",
            "z",
            "_",
            " ",
            ".",
            "7",
            "İ",
            "I\u{307}",
            "ı",
            "Σ",
            "ς",
            "σ",
            "ß",
            "ẞ",
            "Å",
            "\u{212B}",
            "K",
            "\u{212A}",
            "ᾳ",
            "\u{345}",
            "한",
            "\u{1112}\u{1161}",
            "\u{301}",
            "\u{323}",
            "ﬁ",
            "𐐀",
            "\u{e000}",
        ];
        let mut out = String::new();
        for _ in 0..self.below(longest + 1) {
            out.push_str(PARTS[self.below(PARTS.len())]);
        }
        out
    }
}

pub fn print(bytes: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    for (at, byte) in bytes.iter().enumerate() {
        out[at % 32] = out[at % 32].wrapping_mul(31).wrapping_add(*byte);
    }
    out
}
