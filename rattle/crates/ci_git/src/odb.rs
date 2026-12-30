//! Хранилище объектов: отдельные файлы, pack, чужие хранилища из `alternates`,
//! подмены из `refs/replace`.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use crate::clock::Clock;
use crate::config::read_small;
use crate::inflate::{inflate_exact, inflate_loose, inflate_prefix, loose_header};
use crate::oid::{Oid, hex_value};
use crate::pack::{EntryKind, Midx, Pack, apply_delta, delta_size};
use crate::paged::PagedFile;
use crate::sha1::object_id;

/// Больше этого объект не распаковывается. Столько же у git занимает
/// `core.bigFileThreshold`: файлы крупнее он считает двоичными.
pub const MAX_OBJECT: usize = 512 * 1024 * 1024;
/// Предел цепочки дельт; сам git не создаёт длиннее 4095.
const MAX_CHAIN: usize = 10_000;
/// Сколько байт можно породить, собирая один объект по цепочке дельт.
const MAX_WORK: u64 = 8 * 1024 * 1024 * 1024;
/// Память под распакованные объекты pack.
const CACHE_BYTES: usize = 48 * 1024 * 1024;
const MAX_ALTERNATES_DEPTH: usize = 5;
const MAX_REPLACE_DEPTH: usize = 5;
/// Сколько раз за вызов искать запасную копию испорченной основы дельты и насколько глубоко:
/// запасная сама бывает дельтой.
const MAX_RESCUES: usize = 100;
const MAX_RESCUE_DEPTH: usize = 8;
/// Сколько раз искать пропавший объект заново, если git тем временем пересобирает pack.
const MAX_RESCANS: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Commit,
    Tree,
    Blob,
    Tag,
}

impl Kind {
    pub fn name(&self) -> &'static str {
        match self {
            Kind::Commit => "commit",
            Kind::Tree => "tree",
            Kind::Blob => "blob",
            Kind::Tag => "tag",
        }
    }

    pub fn from_name(name: &str) -> Option<Kind> {
        match name {
            "commit" => Some(Kind::Commit),
            "tree" => Some(Kind::Tree),
            "blob" => Some(Kind::Blob),
            "tag" => Some(Kind::Tag),
            _ => None,
        }
    }

    fn from_code(code: u8) -> Option<Kind> {
        match code {
            1 => Some(Kind::Commit),
            2 => Some(Kind::Tree),
            3 => Some(Kind::Blob),
            4 => Some(Kind::Tag),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Object {
    pub kind: Kind,
    pub data: Rc<Vec<u8>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadError {
    Missing,
    Corrupt,
    TooLarge,
}

pub struct Odb {
    /// Каталоги `objects`: свой, затем чужие.
    dirs: Vec<String>,
    packs: Vec<Pack>,
    midxs: Vec<Midx>,
    /// Какие pack были в папках, когда их перечисляли.
    seen: Vec<String>,
    /// Pack, в котором нашёлся прошлый объект: соседи обычно рядом.
    last: usize,
    young: BTreeMap<(usize, u64), Object>,
    old: BTreeMap<(usize, u64), Object>,
    young_bytes: usize,
    pub replace: BTreeMap<Oid, Oid>,
    /// Имена отдельных объектов по первому байту.
    loose: BTreeMap<u8, BTreeSet<Oid>>,
    /// Счёт объектов в pack для длины сокращённого имени.
    count: Option<u64>,
    clock: Clock,
    rescues: usize,
}

impl Odb {
    pub fn open(objects: &str) -> Odb {
        Odb::open_until(objects, Clock::default())
    }

    pub fn open_until(objects: &str, clock: Clock) -> Odb {
        let mut odb = Odb {
            dirs: Vec::new(),
            packs: Vec::new(),
            midxs: Vec::new(),
            seen: Vec::new(),
            last: 0,
            young: BTreeMap::new(),
            old: BTreeMap::new(),
            young_bytes: 0,
            replace: BTreeMap::new(),
            loose: BTreeMap::new(),
            count: None,
            clock,
            rescues: 0,
        };
        odb.dirs.push(objects.to_string());
        odb.add_alternates(objects);
        odb.seen = odb.listing();
        odb.scan();
        odb
    }

    fn scan(&mut self) {
        for dir in self.dirs.clone().iter() {
            self.add_packs(dir);
        }
    }

    /// Имена pack и отметка `multi-pack-index`: по ним видно, что папки изменились.
    fn listing(&self) -> Vec<String> {
        let mut out = Vec::new();
        for dir in self.dirs.iter() {
            let folder = format!("{dir}/pack");
            for name in list_names(&folder) {
                if name.ends_with(".idx") {
                    out.push(format!("{folder}/{name}"));
                }
            }
            if let Ok(meta) = std::fs::metadata(format!("{folder}/multi-pack-index")) {
                out.push(format!(
                    "{folder} {} {:?}",
                    meta.len(),
                    meta.modified().ok()
                ));
            }
        }
        out.sort();
        out
    }

    /// Перечисляет pack заново, если `git gc` или `git repack` успели их сменить.
    fn rescan(&mut self) -> bool {
        let seen = self.listing();
        if seen == self.seen {
            return false;
        }
        self.seen = seen;
        self.packs = Vec::new();
        self.midxs = Vec::new();
        self.last = 0;
        // Ключи этих карт — номера прежних pack.
        self.young = BTreeMap::new();
        self.old = BTreeMap::new();
        self.young_bytes = 0;
        self.loose = BTreeMap::new();
        self.count = None;
        self.scan();
        true
    }

    fn add_alternates(&mut self, objects: &str) {
        let mut queue = vec![(objects.to_string(), 0usize)];
        let mut known = BTreeSet::new();
        known.insert(objects.to_string());
        known.insert(crate::config::real_path(objects));
        while let Some((dir, depth)) = queue.pop() {
            if depth > MAX_ALTERNATES_DEPTH {
                continue;
            }
            let raw = match read_small(&format!("{dir}/info/alternates")) {
                Some(raw) => raw,
                None => continue,
            };
            for line in raw.split(|byte| *byte == b'\n') {
                if line.is_empty() || line[0] == b'#' {
                    continue;
                }
                if self.clock.is_over() {
                    return;
                }
                let path = match unquote_c(line) {
                    Some(path) => path,
                    None => line.to_vec(),
                };
                let path = String::from_utf8_lossy(&path).to_string();
                let full = if path.starts_with('/') {
                    path
                } else {
                    format!("{dir}/{path}")
                };
                let real = match std::fs::canonicalize(&full) {
                    Ok(real) => real,
                    Err(_) => continue,
                };
                let real = match real.to_str() {
                    Some(real) => real.to_string(),
                    None => continue,
                };
                if known.contains(&real) || !is_dir(&real) {
                    continue;
                }
                known.insert(real.clone());
                self.dirs.push(real.clone());
                queue.push((real, depth + 1));
            }
        }
    }

    fn add_packs(&mut self, dir: &str) {
        let folder = format!("{dir}/pack");
        let mut covered = BTreeSet::new();
        if let Some(mut midx) = Midx::open(&format!("{folder}/multi-pack-index")) {
            for name in midx.pack_names.clone().iter() {
                let stem = match name.strip_suffix(".idx") {
                    Some(stem) => stem,
                    None => match name.strip_suffix(".pack") {
                        Some(stem) => stem,
                        None => name.as_str(),
                    },
                };
                midx.packs.push(self.packs.len());
                self.push_pack(format!("{folder}/{stem}"), true);
                covered.insert(stem.to_string());
            }
            self.midxs.push(midx);
        }
        let mut stems = Vec::new();
        for name in list_names(&folder) {
            if let Some(stem) = name.strip_suffix(".idx") {
                if !covered.contains(stem) && is_file(&format!("{folder}/{stem}.pack")) {
                    stems.push(stem.to_string());
                }
            }
        }
        stems.sort();
        for stem in stems.iter() {
            self.push_pack(format!("{folder}/{stem}"), false);
        }
    }

    fn push_pack(&mut self, base: String, in_midx: bool) {
        let mut pack = Pack::new(base, in_midx);
        pack.clock = self.clock;
        self.packs.push(pack);
    }

    /// Имя, под которым объект читается на самом деле.
    pub fn replaced(&self, oid: &Oid) -> Option<Oid> {
        let mut current = *oid;
        for _ in 0..MAX_REPLACE_DEPTH {
            match self.replace.get(&current) {
                Some(next) => current = *next,
                None => return Some(current),
            }
        }
        None
    }

    /// Прочитать объект с учётом подмен.
    pub fn read(&mut self, oid: &Oid) -> Result<Object, ReadError> {
        match self.replaced(oid) {
            Some(real) => self.read_exact(&real),
            None => Err(ReadError::Corrupt),
        }
    }

    /// Прочитать и сверить содержимое с именем.
    pub fn read_checked(&mut self, oid: &Oid) -> Result<Object, ReadError> {
        let real = match self.replaced(oid) {
            Some(real) => real,
            None => return Err(ReadError::Corrupt),
        };
        let object = self.read_exact(&real)?;
        if object_id(object.kind.name(), &object.data) != real {
            return Err(ReadError::Corrupt);
        }
        Ok(object)
    }

    /// Прочитать объект без подмен. Повреждённая копия не мешает взять другую.
    pub fn read_exact(&mut self, oid: &Oid) -> Result<Object, ReadError> {
        let mut outcome = self.read_once(oid);
        for _ in 0..MAX_RESCANS {
            match outcome {
                Ok(_) | Err(ReadError::TooLarge) => break,
                Err(_) => {}
            }
            if !self.rescan() {
                break;
            }
            outcome = self.read_once(oid);
        }
        outcome
    }

    fn read_once(&mut self, oid: &Oid) -> Result<Object, ReadError> {
        let mut failure = ReadError::Missing;
        if let Some((pack, offset)) = self.place(oid) {
            match self.unpack(pack, offset, 0) {
                Ok(object) => return Ok(object),
                Err(error) => failure = error,
            }
            for (pack, offset) in self.other_places(oid, pack) {
                if let Ok(object) = self.unpack(pack, offset, 0) {
                    return Ok(object);
                }
            }
        }
        self.read_loose(oid, failure)
    }

    /// Прочитать отдельный файл объекта. `failure` — чем кончился поиск в pack.
    fn read_loose(&mut self, oid: &Oid, failure: ReadError) -> Result<Object, ReadError> {
        let mut failure = failure;
        for index in 0..self.dirs.len() {
            let path = loose_path(&self.dirs[index], oid);
            let mut file = match PagedFile::open(&path) {
                Some(file) => file,
                None => continue,
            };
            file.clock = self.clock;
            match inflate_loose(&mut file, MAX_OBJECT) {
                Ok((name, data)) => {
                    if let Some(kind) = Kind::from_name(&name) {
                        return Ok(Object {
                            kind,
                            data: Rc::new(data),
                        });
                    }
                    failure = ReadError::Corrupt;
                }
                Err(crate::inflate::InflateError::TooLarge) => failure = ReadError::TooLarge,
                Err(_) => failure = ReadError::Corrupt,
            }
        }
        Err(failure)
    }

    /// Тип и размер объекта без распаковки содержимого.
    pub fn info(&mut self, oid: &Oid) -> Option<(Kind, u64)> {
        let real = self.replaced(oid)?;
        let mut found = self.info_once(&real);
        for _ in 0..MAX_RESCANS {
            if found.is_some() || !self.rescan() {
                break;
            }
            found = self.info_once(&real);
        }
        found
    }

    fn info_once(&mut self, real: &Oid) -> Option<(Kind, u64)> {
        if let Some((pack, offset)) = self.place(real) {
            if let Some(found) = self.packed_info(pack, offset) {
                return Some(found);
            }
            for (pack, offset) in self.other_places(real, pack) {
                if let Some(found) = self.packed_info(pack, offset) {
                    return Some(found);
                }
            }
            // Испорчена основа дельты: вид и размер узнаются из восстановленного объекта.
            if let Ok(object) = self.read_once(real) {
                return Some((object.kind, object.data.len() as u64));
            }
        }
        for index in 0..self.dirs.len() {
            let path = loose_path(&self.dirs[index], real);
            let mut file = match PagedFile::open(&path) {
                Some(file) => file,
                None => continue,
            };
            if let Ok((name, size)) = loose_header(&mut file) {
                if let Some(kind) = Kind::from_name(&name) {
                    return Some((kind, size));
                }
            }
        }
        None
    }

    pub fn exists(&mut self, oid: &Oid) -> bool {
        self.exists_now(oid) || (self.rescan() && self.exists_now(oid))
    }

    fn exists_now(&mut self, oid: &Oid) -> bool {
        if self.place(oid).is_some() {
            return true;
        }
        self.dirs
            .iter()
            .any(|dir: &String| is_file(&loose_path(dir, oid)))
    }

    /// Первая копия объекта в pack; начинать с того, где нашёлся прошлый.
    fn place(&mut self, oid: &Oid) -> Option<(usize, u64)> {
        for midx in self.midxs.iter_mut() {
            if let Some((pack, offset)) = midx.find(oid) {
                self.packs[pack].used = true;
                return Some((pack, offset));
            }
        }
        if self.last < self.packs.len() && !self.packs[self.last].in_midx {
            if let Some(offset) = self.packs[self.last].find(oid) {
                return Some((self.last, offset));
            }
        }
        for index in 0..self.packs.len() {
            if index == self.last || self.packs[index].in_midx {
                continue;
            }
            if let Some(offset) = self.packs[index].find(oid) {
                self.last = index;
                return Some((index, offset));
            }
        }
        None
    }

    /// Копии в остальных pack: нужны, только если первая испорчена.
    fn other_places(&mut self, oid: &Oid, first: usize) -> Vec<(usize, u64)> {
        let mut out = Vec::new();
        for index in 0..self.packs.len() {
            if index != first {
                if let Some(offset) = self.packs[index].find(oid) {
                    out.push((index, offset));
                }
            }
        }
        out
    }

    fn cached(&mut self, key: &(usize, u64)) -> Option<Object> {
        if let Some(object) = self.young.get(key) {
            return Some(object.clone());
        }
        let object = self.old.remove(key)?;
        self.remember(*key, object.clone());
        Some(object)
    }

    /// Два поколения вместо точного учёта давности: переполнилось молодое —
    /// старое выбрасывается целиком.
    fn remember(&mut self, key: (usize, u64), object: Object) {
        let size = object.data.len() + 64;
        if size > CACHE_BYTES / 4 {
            return;
        }
        if self.young_bytes + size > CACHE_BYTES {
            self.old = std::mem::take(&mut self.young);
            self.young_bytes = 0;
        }
        self.young_bytes += size;
        self.young.insert(key, object);
    }

    /// Собрать объект по цепочке дельт. Испорченное звено заменяет копия того же объекта
    /// из другого места; копию самого искомого объекта ищет `read_once`.
    fn unpack(&mut self, pack: usize, offset: u64, depth: usize) -> Result<Object, ReadError> {
        let mut chain: Vec<(u64, u64, usize)> = Vec::new();
        let mut at = offset;
        let mut found;
        loop {
            if let Some(hit) = self.cached(&(pack, at)) {
                found = Ok(hit);
                break;
            }
            let entry = match self.packs[pack].entry(at) {
                Some(entry) => entry,
                None => {
                    found = Err(ReadError::Corrupt);
                    break;
                }
            };
            if entry.size > MAX_OBJECT as u64 {
                return Err(ReadError::TooLarge);
            }
            let size = entry.size as usize;
            let base = match entry.kind {
                EntryKind::Plain(code) => {
                    found = self.plain(pack, at, code, entry.data_at, size);
                    break;
                }
                EntryKind::Offset(base) => Some(base),
                EntryKind::Named(base) => self.packs[pack].find(&base),
            };
            let base = match base {
                Some(base) => base,
                None => {
                    found = Err(ReadError::Corrupt);
                    break;
                }
            };
            chain.push((at, entry.data_at, size));
            at = base;
            if chain.len() > MAX_CHAIN || self.clock.is_over() {
                return Err(ReadError::Corrupt);
            }
        }
        let mut work = 0u64;
        while let Some((entry_at, data_at, size)) = chain.pop() {
            let base = match found {
                Ok(base) => base,
                Err(error) => match self.rescue(pack, at, depth) {
                    Some(base) => base,
                    None => {
                        found = Err(error);
                        at = entry_at;
                        continue;
                    }
                },
            };
            found = self.patch(pack, entry_at, data_at, size, &base, &mut work);
            if matches!(found, Err(ReadError::TooLarge)) || self.clock.is_over() {
                break;
            }
            at = entry_at;
        }
        found
    }

    /// Объект, записанный в pack целиком.
    fn plain(
        &mut self,
        pack: usize,
        at: u64,
        code: u8,
        data_at: u64,
        size: usize,
    ) -> Result<Object, ReadError> {
        let kind = match Kind::from_code(code) {
            Some(kind) => kind,
            None => return Err(ReadError::Corrupt),
        };
        let object = Object {
            kind,
            data: Rc::new(self.inflate(pack, data_at, size)?),
        };
        self.remember((pack, at), object.clone());
        Ok(object)
    }

    /// Приложить дельту, которая лежит в `data_at`, к основе.
    fn patch(
        &mut self,
        pack: usize,
        entry_at: u64,
        data_at: u64,
        size: usize,
        base: &Object,
        work: &mut u64,
    ) -> Result<Object, ReadError> {
        let delta = self.inflate(pack, data_at, size)?;
        let data = match apply_delta(&base.data, &delta, MAX_OBJECT) {
            Some(data) => data,
            None => return Err(ReadError::Corrupt),
        };
        *work = work.saturating_add(data.len() as u64 + delta.len() as u64);
        if *work > MAX_WORK {
            return Err(ReadError::TooLarge);
        }
        let object = Object {
            kind: base.kind,
            data: Rc::new(data),
        };
        self.remember((pack, entry_at), object.clone());
        Ok(object)
    }

    /// Другая копия объекта, который в этом pack испорчен. Дорого, но нужно только
    /// повреждённому репозиторию.
    fn rescue(&mut self, pack: usize, at: u64, depth: usize) -> Option<Object> {
        if depth >= MAX_RESCUE_DEPTH || self.rescues >= MAX_RESCUES {
            return None;
        }
        self.rescues += 1;
        let oid = self.packs[pack].name_at(at)?;
        let mut found = None;
        for (other, offset) in self.other_places(&oid, pack) {
            found = self.unpack(other, offset, depth + 1).ok();
            if found.is_some() {
                break;
            }
        }
        let object = match found {
            Some(object) => object,
            None => self.read_loose(&oid, ReadError::Corrupt).ok()?,
        };
        self.remember((pack, at), object.clone());
        Some(object)
    }

    fn inflate(&mut self, pack: usize, at: u64, size: usize) -> Result<Vec<u8>, ReadError> {
        let file = match self.packs[pack].data() {
            Some(file) => file,
            None => return Err(ReadError::Corrupt),
        };
        let end = file.len().saturating_sub(20);
        inflate_exact(file, at, end, size).map_err(|_| ReadError::Corrupt)
    }

    fn packed_info(&mut self, pack: usize, offset: u64) -> Option<(Kind, u64)> {
        let mut at = offset;
        let mut size: Option<u64> = None;
        for _ in 0..MAX_CHAIN {
            if let Some(hit) = self.cached(&(pack, at)) {
                return Some((hit.kind, size.unwrap_or(hit.data.len() as u64)));
            }
            let entry = self.packs[pack].entry(at)?;
            if let EntryKind::Plain(code) = entry.kind {
                return Some((Kind::from_code(code)?, size.unwrap_or(entry.size)));
            }
            if size.is_none() {
                let file = self.packs[pack].data()?;
                let end = file.len().saturating_sub(20);
                let start = inflate_prefix(file, entry.data_at, end, 20).ok()?;
                let mut cursor = 0;
                delta_size(&start, &mut cursor)?;
                size = Some(delta_size(&start, &mut cursor)?);
            }
            at = match entry.kind {
                EntryKind::Offset(base) => base,
                EntryKind::Named(base) => self.packs[pack].find(&base)?,
                EntryKind::Plain(_) => return None,
            };
        }
        None
    }

    /// Имена всех объектов хранилища, по возрастанию.
    pub fn all(&mut self) -> Vec<Oid> {
        let mut out = BTreeSet::new();
        for pack in self.packs.iter_mut() {
            if let Some(index) = pack.index() {
                for number in 0..index.count {
                    if let Some(name) = index.name(number) {
                        out.insert(name);
                    }
                }
            }
        }
        for first in 0..256u32 {
            for name in self.loose_names(first as u8) {
                out.insert(name);
            }
        }
        out.into_iter().collect()
    }

    fn loose_names(&mut self, first: u8) -> Vec<Oid> {
        if !self.loose.contains_key(&first) {
            let mut names = BTreeSet::new();
            for dir in self.dirs.iter() {
                for name in list_names(&format!("{dir}/{first:02x}")) {
                    if name.len() == 38 {
                        if let Some(oid) = Oid::from_hex(format!("{first:02x}{name}").as_bytes()) {
                            names.insert(oid);
                        }
                    }
                }
            }
            self.loose.insert(first, names);
        }
        match self.loose.get(&first) {
            Some(names) => names.iter().copied().collect(),
            None => Vec::new(),
        }
    }

    /// Все объекты, имя которых начинается с `prefix` (от двух цифр).
    pub fn with_prefix(&mut self, prefix: &str) -> Vec<Oid> {
        let found = self.with_prefix_now(prefix);
        if found.is_empty() && self.rescan() {
            return self.with_prefix_now(prefix);
        }
        found
    }

    fn with_prefix_now(&mut self, prefix: &str) -> Vec<Oid> {
        let mut low = [0u8; 20];
        let mut len = 0;
        for byte in prefix.bytes() {
            let value = match hex_value(byte) {
                Some(value) => value,
                None => return Vec::new(),
            };
            if len >= 40 {
                return Vec::new();
            }
            low[len / 2] |= if len % 2 == 0 { value << 4 } else { value };
            len += 1;
        }
        let low = Oid { bytes: low };
        let mut out = BTreeSet::new();
        for name in self.loose_names(low.bytes[0]) {
            if name.same_prefix(&low, len) {
                out.insert(name);
            }
        }
        for midx in self.midxs.iter_mut() {
            let mut number = match midx.lower_bound(&low) {
                Some((number, _)) => number,
                None => continue,
            };
            while let Some(name) = midx.name(number) {
                if !name.same_prefix(&low, len) {
                    break;
                }
                out.insert(name);
                number += 1;
            }
        }
        for pack in self.packs.iter_mut() {
            if pack.in_midx {
                continue;
            }
            let index = match pack.index() {
                Some(index) => index,
                None => continue,
            };
            let mut number = match index.lower_bound(&low) {
                Some((number, _)) => number,
                None => continue,
            };
            while let Some(name) = index.name(number) {
                if !name.same_prefix(&low, len) {
                    break;
                }
                out.insert(name);
                number += 1;
            }
        }
        out.into_iter().collect()
    }

    /// Забыть, какие pack уже открывались: для git это новый процесс.
    pub fn forget_usage(&mut self) {
        self.count = None;
        for pack in self.packs.iter_mut() {
            pack.used = false;
        }
    }

    /// Счёт объектов, по которому git выбирает длину сокращения. Pack из
    /// multi-pack-index учитывается ещё раз, если уже открывался.
    fn approximate_count(&mut self) -> u64 {
        if let Some(count) = self.count {
            return count;
        }
        let mut count = 0u64;
        for midx in self.midxs.iter() {
            count += midx.count as u64;
        }
        for pack in self.packs.iter_mut() {
            if pack.in_midx && !pack.used {
                continue;
            }
            if let Some(index) = pack.index() {
                count += index.count as u64;
            }
        }
        self.count = Some(count);
        count
    }

    /// Сокращённое имя: длина по числу объектов, но не короче однозначной.
    /// `wanted` — длина из `core.abbrev`; `None` — выбрать самому.
    pub fn abbreviate(&mut self, oid: &Oid, wanted: Option<usize>) -> String {
        let mut len = match wanted {
            Some(len) => len,
            None => {
                let count = self.approximate_count();
                let bits = if count == 0 {
                    0
                } else {
                    63 - count.leading_zeros() as usize
                };
                (bits + 1).div_ceil(2).max(7)
            }
        };
        let hex = oid.to_hex();
        if len >= 40 || len == 0 {
            return hex;
        }
        for midx in self.midxs.iter_mut() {
            if let Some((number, found)) = midx.lower_bound(oid) {
                let after = if found { number + 1 } else { number };
                if let Some(name) = midx.name(after) {
                    len = len.max(oid.common_prefix(&name) + 1);
                }
                if number > 0 {
                    if let Some(name) = midx.name(number - 1) {
                        len = len.max(oid.common_prefix(&name) + 1);
                    }
                }
            }
        }
        for pack in self.packs.iter_mut() {
            if pack.in_midx {
                continue;
            }
            let index = match pack.index() {
                Some(index) => index,
                None => continue,
            };
            if let Some((number, found)) = index.lower_bound(oid) {
                let after = if found { number + 1 } else { number };
                if let Some(name) = index.name(after) {
                    len = len.max(oid.common_prefix(&name) + 1);
                }
                if number > 0 {
                    if let Some(name) = index.name(number - 1) {
                        len = len.max(oid.common_prefix(&name) + 1);
                    }
                }
            }
        }
        for name in self.loose_names(oid.bytes[0]) {
            if name != *oid {
                len = len.max(oid.common_prefix(&name) + 1);
            }
        }
        let len = len.min(40);
        hex[..len].to_string()
    }
}

fn loose_path(dir: &str, oid: &Oid) -> String {
    let hex = oid.to_hex();
    format!("{dir}/{}/{}", &hex[..2], &hex[2..])
}

pub fn is_file(path: &str) -> bool {
    match std::fs::metadata(path) {
        Ok(meta) => meta.is_file(),
        Err(_) => false,
    }
}

pub fn is_dir(path: &str) -> bool {
    match std::fs::metadata(path) {
        Ok(meta) => meta.is_dir(),
        Err(_) => false,
    }
}

/// Имена в папке; имена не в UTF-8 пропускаются.
pub fn list_names(folder: &str) -> Vec<String> {
    let mut out = Vec::new();
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(_) => return out,
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => continue,
        };
        if let Some(name) = entry.file_name().to_str() {
            out.push(name.to_string());
        }
    }
    out
}

/// Строка в кавычках C, как её пишет git; без открывающей кавычки — `None`.
pub fn unquote_c(text: &[u8]) -> Option<Vec<u8>> {
    if text.first() != Some(&b'"') {
        return None;
    }
    let mut out = Vec::new();
    let mut at = 1;
    loop {
        let byte = *text.get(at)?;
        at += 1;
        if byte == b'"' {
            return Some(out);
        }
        if byte != b'\\' {
            out.push(byte);
            continue;
        }
        let code = *text.get(at)?;
        at += 1;
        let value = match code {
            b'a' => 7,
            b'b' => 8,
            b'f' => 12,
            b'n' => b'\n',
            b'r' => b'\r',
            b't' => b'\t',
            b'v' => 11,
            b'\\' | b'"' => code,
            b'0'..=b'3' => {
                let second = *text.get(at)?;
                let third = *text.get(at + 1)?;
                if !(b'0'..=b'7').contains(&second) || !(b'0'..=b'7').contains(&third) {
                    return None;
                }
                at += 2;
                (code - b'0') * 64 + (second - b'0') * 8 + (third - b'0')
            }
            _ => return None,
        };
        out.push(value);
    }
}
