//! Pack-файлы: индекс (версии 1 и 2), multi-pack-index и заголовки записей.

use crate::clock::Clock;
use crate::oid::Oid;
use crate::paged::{PagedFile, be32, be64};

/// Больше pack в multi-pack-index не бывает: имя в нём занимает байты, а в памяти — сотни.
const MAX_PACKS: u32 = 100_000;

/// Индекс одного pack.
pub struct Index {
    file: PagedFile,
    version: u32,
    fanout: Vec<u32>,
    pub count: u32,
    /// Контрольная сумма pack, для которого построен индекс.
    pack_sum: Oid,
}

/// Один pack: файлы открываются при первом обращении.
pub struct Pack {
    /// Путь без расширения.
    pub base: String,
    index: Option<Index>,
    data: Option<PagedFile>,
    broken: bool,
    /// Pack описан в multi-pack-index, по своему индексу он не ищется.
    pub in_midx: bool,
    /// Через multi-pack-index сюда уже обращались: у git от этого зависит счёт объектов.
    pub used: bool,
    /// Срок вызова: передаётся файлу с объектами.
    pub clock: Clock,
}

pub struct Midx {
    file: PagedFile,
    fanout: Vec<u32>,
    pub count: u32,
    names_at: u64,
    offsets_at: u64,
    large_at: u64,
    large_count: u64,
    /// Номера pack в общем списке хранилища.
    pub packs: Vec<usize>,
    pub pack_names: Vec<String>,
}

/// Что написано в заголовке записи pack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    /// 1 — commit, 2 — tree, 3 — blob, 4 — tag.
    Plain(u8),
    /// База лежит раньше в том же pack.
    Offset(u64),
    /// База названа по имени.
    Named(Oid),
}

#[derive(Clone, Copy, Debug)]
pub struct Entry {
    pub kind: EntryKind,
    pub size: u64,
    /// Где начинается сжатый поток.
    pub data_at: u64,
}

fn read_fanout(file: &mut PagedFile, at: u64) -> Option<Vec<u32>> {
    let raw = file.read(at, 1024)?;
    let mut fanout = Vec::with_capacity(256);
    let mut previous = 0;
    for index in 0..256 {
        let value = be32(&raw, index * 4);
        if value < previous {
            return None;
        }
        previous = value;
        fanout.push(value);
    }
    Some(fanout)
}

/// Место первого имени не меньше искомого среди записей шириной `step`,
/// которые начинаются в `base`; имя лежит со сдвигом `shift` внутри записи.
fn lower_bound(
    file: &mut PagedFile,
    fanout: &[u32],
    base: u64,
    step: u64,
    shift: u64,
    oid: &Oid,
) -> Option<(u32, bool)> {
    let first = oid.bytes[0] as usize;
    let mut low = if first == 0 { 0 } else { fanout[first - 1] };
    let mut high = fanout[first];
    let mut found = false;
    while low < high {
        let middle = low + (high - low) / 2;
        let name = file.read(base + middle as u64 * step + shift, 20)?;
        let name = Oid::from_slice(&name)?;
        if name < *oid {
            low = middle + 1;
        } else {
            found = found || name == *oid;
            high = middle;
        }
    }
    Some((low, found))
}

impl Index {
    pub fn open(path: &str) -> Option<Index> {
        Index::read(PagedFile::open(path)?)
    }

    pub fn read(mut file: PagedFile) -> Option<Index> {
        let head = file.read(0, 8)?;
        let magic = be32(&head, 0);
        let version = if magic == 0xff744f63 {
            be32(&head, 4)
        } else {
            1
        };
        if version > 2 || (magic == 0xff744f63 && version != 2) {
            return None;
        }
        let fanout_at = if version == 2 { 8 } else { 0 };
        let fanout = read_fanout(&mut file, fanout_at)?;
        let count = fanout[255];
        let total = count as u64;
        let least = if version == 2 {
            8 + 1024 + total * 28 + 40
        } else {
            1024 + total * 24 + 40
        };
        // Таблица больших смещений бывает только у версии 2.
        let most = if version == 2 {
            least + total * 8
        } else {
            least
        };
        if file.len() < least || file.len() > most {
            return None;
        }
        let tail = file.read(file.len() - 40, 20)?;
        let pack_sum = Oid::from_slice(&tail)?;
        Some(Index {
            file,
            version,
            fanout,
            count,
            pack_sum,
        })
    }

    /// Номер первой записи с именем не меньше `oid` и точное ли это совпадение.
    pub fn lower_bound(&mut self, oid: &Oid) -> Option<(u32, bool)> {
        let (base, step, shift) = if self.version == 2 {
            (1032, 20, 0)
        } else {
            (1024, 24, 4)
        };
        lower_bound(&mut self.file, &self.fanout, base, step, shift, oid)
    }

    pub fn name(&mut self, number: u32) -> Option<Oid> {
        if number >= self.count {
            return None;
        }
        let at = if self.version == 2 {
            1032 + number as u64 * 20
        } else {
            1024 + number as u64 * 24 + 4
        };
        Oid::from_slice(&self.file.read(at, 20)?)
    }

    pub fn offset(&mut self, number: u32) -> Option<u64> {
        if number >= self.count {
            return None;
        }
        if self.version == 1 {
            return Some(self.file.u32_at(1024 + number as u64 * 24)? as u64);
        }
        let total = self.count as u64;
        let small = self.file.u32_at(1032 + total * 24 + number as u64 * 4)?;
        if small & 0x8000_0000 == 0 {
            return Some(small as u64);
        }
        let large = (small & 0x7fff_ffff) as u64;
        let at = 1032 + total * 28 + large * 8;
        if at + 8 + 40 > self.file.len() {
            return None;
        }
        Some(be64(&self.file.read(at, 8)?, 0))
    }
}

impl Pack {
    pub fn new(base: String, in_midx: bool) -> Pack {
        Pack {
            base,
            index: None,
            data: None,
            broken: false,
            in_midx,
            used: false,
            clock: Clock::default(),
        }
    }

    pub fn index(&mut self) -> Option<&mut Index> {
        if self.index.is_none() && !self.broken {
            self.index = Index::open(&format!("{}.idx", self.base));
            if self.index.is_none() {
                self.broken = true;
            }
        }
        self.index.as_mut()
    }

    /// Файл с объектами; заголовок и контрольная сумма сверены с индексом.
    pub fn data(&mut self) -> Option<&mut PagedFile> {
        if self.data.is_none() && !self.broken {
            self.data = self.open_data();
            if self.data.is_none() {
                self.broken = true;
            }
        }
        self.data.as_mut()
    }

    fn open_data(&mut self) -> Option<PagedFile> {
        let path = format!("{}.pack", self.base);
        let (count, sum) = {
            let index = self.index()?;
            (index.count, index.pack_sum)
        };
        let mut file = PagedFile::open(&path)?;
        file.clock = self.clock;
        if file.len() < 32 {
            return None;
        }
        let head = file.read(0, 12)?;
        let version = be32(&head, 4);
        if &head[..4] != b"PACK" || !(2..=3).contains(&version) || be32(&head, 8) != count {
            return None;
        }
        let tail = file.read(file.len() - 20, 20)?;
        if Oid::from_slice(&tail)? != sum {
            return None;
        }
        Some(file)
    }

    /// Смещение объекта по индексу этого pack.
    pub fn find(&mut self, oid: &Oid) -> Option<u64> {
        let index = self.index()?;
        let (number, found) = index.lower_bound(oid)?;
        if !found {
            return None;
        }
        index.offset(number)
    }

    /// Имя объекта, который лежит по этому смещению: просмотр всего индекса, поэтому
    /// только для повреждённых pack.
    pub fn name_at(&mut self, offset: u64) -> Option<Oid> {
        let index = self.index()?;
        for number in 0..index.count {
            if index.offset(number) == Some(offset) {
                return index.name(number);
            }
        }
        None
    }

    /// Конец области записей: дальше только контрольная сумма.
    pub fn end(&self) -> u64 {
        match &self.data {
            Some(data) => data.len().saturating_sub(20),
            None => 0,
        }
    }

    pub fn entry(&mut self, offset: u64) -> Option<Entry> {
        let file = self.data()?;
        let end = file.len().saturating_sub(20);
        if offset < 12 || offset >= end {
            return None;
        }
        let mut raw = Vec::with_capacity(48);
        file.append(offset, 48, &mut raw);
        let entry = parse_entry(&raw, offset)?;
        if entry.data_at >= end {
            None
        } else {
            Some(entry)
        }
    }
}

/// Разобрать заголовок записи, которая лежит в pack по смещению `offset`.
pub fn parse_entry(raw: &[u8], offset: u64) -> Option<Entry> {
    let first = *raw.first()?;
    let code = (first >> 4) & 7;
    let mut size = (first & 15) as u64;
    let mut shift = 4u32;
    let mut at = 1;
    let mut byte = first;
    while byte & 0x80 != 0 {
        byte = *raw.get(at)?;
        at += 1;
        if shift > 57 {
            return None;
        }
        size |= ((byte & 0x7f) as u64) << shift;
        shift += 7;
    }
    let kind = match code {
        1..=4 => EntryKind::Plain(code),
        6 => {
            let mut byte = *raw.get(at)?;
            at += 1;
            let mut distance = (byte & 0x7f) as u64;
            while byte & 0x80 != 0 {
                byte = *raw.get(at)?;
                at += 1;
                distance = distance.checked_add(1)?;
                if distance > u64::MAX >> 7 {
                    return None;
                }
                distance = (distance << 7) | (byte & 0x7f) as u64;
            }
            if distance == 0 || distance >= offset {
                return None;
            }
            EntryKind::Offset(offset - distance)
        }
        7 => {
            let name = Oid::at(raw, at)?;
            at += 20;
            EntryKind::Named(name)
        }
        _ => return None,
    };
    Some(Entry {
        kind,
        size,
        data_at: offset + at as u64,
    })
}

/// Размер из начала дельты: по семь бит, младшие первыми.
pub fn delta_size(delta: &[u8], at: &mut usize) -> Option<u64> {
    let mut size = 0u64;
    let mut shift = 0u32;
    loop {
        let byte = *delta.get(*at)?;
        *at += 1;
        if shift > 63 || (shift == 63 && byte & 0x7e != 0) {
            return None;
        }
        size |= ((byte & 0x7f) as u64) << shift;
        shift += 7;
        if byte & 0x80 == 0 {
            return Some(size);
        }
    }
}

/// Применить дельту. Память ограничена объявленным размером не больше `limit`.
pub fn apply_delta(base: &[u8], delta: &[u8], limit: usize) -> Option<Vec<u8>> {
    let mut at = 0;
    if delta_size(delta, &mut at)? != base.len() as u64 {
        return None;
    }
    let size = delta_size(delta, &mut at)?;
    if size > limit as u64 {
        return None;
    }
    let size = size as usize;
    let mut out: Vec<u8> = Vec::with_capacity(size.min(1 << 20));
    while at < delta.len() {
        let command = delta[at];
        at += 1;
        if command & 0x80 != 0 {
            let mut from = 0usize;
            let mut count = 0usize;
            for bit in 0..4 {
                if command & (1 << bit) != 0 {
                    from |= (*delta.get(at)? as usize) << (8 * bit);
                    at += 1;
                }
            }
            for bit in 0..3 {
                if command & (16 << bit) != 0 {
                    count |= (*delta.get(at)? as usize) << (8 * bit);
                    at += 1;
                }
            }
            if count == 0 {
                count = 0x10000;
            }
            let end = from.checked_add(count)?;
            let part = base.get(from..end)?;
            if out.len() + count > size {
                return None;
            }
            out.extend_from_slice(part);
        } else if command != 0 {
            let count = command as usize;
            let part = delta.get(at..at + count)?;
            if out.len() + count > size {
                return None;
            }
            out.extend_from_slice(part);
            at += count;
        } else {
            return None;
        }
    }
    if out.len() == size { Some(out) } else { None }
}

impl Midx {
    pub fn open(path: &str) -> Option<Midx> {
        Midx::read(PagedFile::open(path)?)
    }

    pub fn read(mut file: PagedFile) -> Option<Midx> {
        let head = file.read(0, 12)?;
        if &head[..4] != b"MIDX" || head[4] != 1 || head[5] != 1 {
            return None;
        }
        let chunks = head[6] as usize;
        let pack_count = be32(&head, 8);
        if pack_count > MAX_PACKS {
            return None;
        }
        let table = file.read(12, (chunks + 1) * 12)?;
        let mut names = (0u64, 0u64);
        let mut fanout_at = (0u64, 0u64);
        let mut lookup = (0u64, 0u64);
        let mut offsets = (0u64, 0u64);
        let mut large = (0u64, 0u64);
        for index in 0..chunks {
            let start = be64(&table, index * 12 + 4);
            let end = be64(&table, (index + 1) * 12 + 4);
            if start > end || end > file.len() {
                return None;
            }
            let place = (start, end - start);
            match &table[index * 12..index * 12 + 4] {
                b"PNAM" => names = place,
                b"OIDF" => fanout_at = place,
                b"OIDL" => lookup = place,
                b"OOFF" => offsets = place,
                b"LOFF" => large = place,
                _ => {}
            }
        }
        if names.0 == 0 || fanout_at.1 != 1024 || lookup.0 == 0 || offsets.0 == 0 {
            return None;
        }
        let fanout = read_fanout(&mut file, fanout_at.0)?;
        let count = fanout[255];
        if lookup.1 != count as u64 * 20 || offsets.1 != count as u64 * 8 {
            return None;
        }
        if names.1 > 64 * 1024 * 1024 {
            return None;
        }
        let raw = file.read(names.0, names.1 as usize)?;
        let mut pack_names = Vec::new();
        let mut at = 0;
        for _ in 0..pack_count {
            let rest = raw.get(at..)?;
            let end = rest.iter().position(|byte| *byte == 0)?;
            pack_names.push(std::str::from_utf8(&rest[..end]).ok()?.to_string());
            at += end + 1;
        }
        Some(Midx {
            file,
            fanout,
            count,
            names_at: lookup.0,
            offsets_at: offsets.0,
            large_at: large.0,
            large_count: large.1 / 8,
            packs: Vec::new(),
            pack_names,
        })
    }

    pub fn lower_bound(&mut self, oid: &Oid) -> Option<(u32, bool)> {
        lower_bound(&mut self.file, &self.fanout, self.names_at, 20, 0, oid)
    }

    pub fn name(&mut self, number: u32) -> Option<Oid> {
        if number >= self.count {
            return None;
        }
        Oid::from_slice(&self.file.read(self.names_at + number as u64 * 20, 20)?)
    }

    /// Номер pack в общем списке и смещение в нём.
    pub fn find(&mut self, oid: &Oid) -> Option<(usize, u64)> {
        let (number, found) = self.lower_bound(oid)?;
        if !found {
            return None;
        }
        let raw = self.file.read(self.offsets_at + number as u64 * 8, 8)?;
        let pack = *self.packs.get(be32(&raw, 0) as usize)?;
        let small = be32(&raw, 4);
        if self.large_at == 0 || small & 0x8000_0000 == 0 {
            return Some((pack, small as u64));
        }
        let large = (small & 0x7fff_ffff) as u64;
        if large >= self.large_count {
            return None;
        }
        Some((
            pack,
            be64(&self.file.read(self.large_at + large * 8, 8)?, 0),
        ))
    }
}
