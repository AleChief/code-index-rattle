//! SHA-1 (FIPS 180-4). Нужен только для сверки объектов git с их именами.

use crate::oid::Oid;

pub struct Sha1 {
    state: [u32; 5],
    block: [u8; 64],
    filled: usize,
    total: u64,
}

impl Sha1 {
    pub fn new() -> Sha1 {
        Sha1 {
            state: [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476, 0xc3d2e1f0],
            block: [0u8; 64],
            filled: 0,
            total: 0,
        }
    }

    pub fn update(&mut self, data: &[u8]) {
        self.total = self.total.wrapping_add(data.len() as u64);
        let mut at = 0;
        while at < data.len() {
            let room = 64 - self.filled;
            let take = room.min(data.len() - at);
            for index in 0..take {
                self.block[self.filled + index] = data[at + index];
            }
            self.filled += take;
            at += take;
            if self.filled == 64 {
                compress(&mut self.state, &self.block);
                self.filled = 0;
            }
        }
    }

    pub fn finish(mut self) -> Oid {
        let bits = self.total.wrapping_mul(8);
        self.block[self.filled] = 0x80;
        for index in self.filled + 1..64 {
            self.block[index] = 0;
        }
        if self.filled + 1 > 56 {
            compress(&mut self.state, &self.block);
            self.block = [0u8; 64];
        }
        let tail = bits.to_be_bytes();
        self.block[56..64].copy_from_slice(&tail);
        compress(&mut self.state, &self.block);
        let mut bytes = [0u8; 20];
        for word in 0..5 {
            let part = self.state[word].to_be_bytes();
            for index in 0..4 {
                bytes[word * 4 + index] = part[index];
            }
        }
        Oid { bytes }
    }
}

fn compress(state: &mut [u32; 5], block: &[u8; 64]) {
    let mut words = [0u32; 80];
    for index in 0..16 {
        let at = index * 4;
        words[index] = ((block[at] as u32) << 24)
            | ((block[at + 1] as u32) << 16)
            | ((block[at + 2] as u32) << 8)
            | (block[at + 3] as u32);
    }
    for index in 16..80 {
        let mixed = words[index - 3] ^ words[index - 8] ^ words[index - 14] ^ words[index - 16];
        words[index] = mixed.rotate_left(1);
    }
    let mut a = state[0];
    let mut b = state[1];
    let mut c = state[2];
    let mut d = state[3];
    let mut e = state[4];
    for index in 0..80 {
        let (mix, constant) = if index < 20 {
            ((b & c) | (!b & d), 0x5a827999u32)
        } else if index < 40 {
            (b ^ c ^ d, 0x6ed9eba1u32)
        } else if index < 60 {
            ((b & c) | (b & d) | (c & d), 0x8f1bbcdcu32)
        } else {
            (b ^ c ^ d, 0xca62c1d6u32)
        };
        let next = a
            .rotate_left(5)
            .wrapping_add(mix)
            .wrapping_add(e)
            .wrapping_add(constant)
            .wrapping_add(words[index]);
        e = d;
        d = c;
        c = b.rotate_left(30);
        b = a;
        a = next;
    }
    state[0] = state[0].wrapping_add(a);
    state[1] = state[1].wrapping_add(b);
    state[2] = state[2].wrapping_add(c);
    state[3] = state[3].wrapping_add(d);
    state[4] = state[4].wrapping_add(e);
}

/// Имя объекта: SHA-1 от «тип размер\0содержимое».
pub fn object_id(kind: &str, data: &[u8]) -> Oid {
    let mut sha = Sha1::new();
    sha.update(format!("{kind} {}\0", data.len()).as_bytes());
    sha.update(data);
    sha.finish()
}
