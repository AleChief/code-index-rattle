//! Участок файла.

use ci_words::bytes::{Read, Reader, fits, put_number};
use ci_words::dictionary::checked;
use ci_words::pages::Pages;
use std::io;

#[derive(Debug, Clone, Copy, Default)]
pub struct Range {
    pub at: u64,
    pub len: u64,
}

impl Range {
    pub fn put(&self, out: &mut Vec<u8>) {
        put_number(out, self.at);
        put_number(out, self.len);
    }

    pub fn take(reader: &mut Reader) -> Read<Range> {
        Ok(Range {
            at: reader.number()?,
            len: reader.number()?,
        })
    }

    /// Лежит ли участок внутри файла длиной `total` и делится ли он на части по `step` байтов.
    pub fn is_within(&self, total: u64, step: u64) -> bool {
        fits(self.at, self.len, total) && self.len % step == 0
    }

    pub fn read(&self, pages: &Pages) -> io::Result<Vec<u8>> {
        match usize::try_from(self.len) {
            Ok(len) => pages.read(self.at, len),
            Err(_) => checked(Err("участок за концом файла")),
        }
    }
}
