//! Содержимое сравниваемых файлов, их вид и настройки сравнения.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use crate::attr::Attrs;
use crate::object::MODE_SUBMODULE;
use crate::odb::{Kind, ReadError};
use crate::oid::Oid;
use crate::repo::Repo;
use crate::treediff::File;
use crate::userdiff::{Class, Drivers};

/// Сколько байт просматривать в поисках нулевого: он выдаёт двоичный файл.
const PROBE: usize = 8000;

pub struct Files {
    pub attrs: Attrs,
    pub drivers: Drivers,
    /// Файлы длиннее этого считаются двоичными.
    big: u64,
    /// Длинные файлы, которые поиск переименований уже прочёл: их вид решает содержимое.
    opened: BTreeSet<(Vec<u8>, Oid)>,
    classes: BTreeMap<Vec<u8>, Option<Class>>,
}

impl Files {
    pub fn new(repo: &mut Repo) -> Result<Files, String> {
        let big = match repo.config.number("core.bigfilethreshold") {
            Some(size) if size >= 0 => size as u64,
            _ => 512 * 1024 * 1024,
        };
        Ok(Files {
            attrs: Attrs::new(repo)?,
            drivers: Drivers::new(&repo.config),
            big,
            opened: BTreeSet::new(),
            classes: BTreeMap::new(),
        })
    }

    /// Вид, назначенный атрибутом `diff`.
    pub fn assigned(&mut self, repo: &mut Repo, path: &[u8]) -> Option<Class> {
        if let Some(known) = self.classes.get(path) {
            return known.clone();
        }
        let values = self.attrs.values(repo, path);
        let class = self.drivers.class(values.get("diff"));
        self.classes.insert(path.to_vec(), class.clone());
        class
    }

    /// Вид файла. Атрибуты действуют только на обычные файлы.
    pub fn class(&mut self, repo: &mut Repo, path: &[u8], file: Option<&File>) -> Class {
        let assigned = match file {
            Some(file) if file.is_regular() => self.assigned(repo, path),
            _ => None,
        };
        assigned.unwrap_or_else(|| Class::Named("default".to_string()))
    }

    pub fn size(&mut self, repo: &mut Repo, file: &File) -> Result<u64, String> {
        match repo.odb.info(&file.oid) {
            Some((_, size)) => Ok(size),
            None => Err(format!("fatal: unable to read {}", file.oid.to_hex())),
        }
    }

    pub fn text(&mut self, repo: &mut Repo, file: &File) -> Result<Rc<Vec<u8>>, String> {
        if file.mode == MODE_SUBMODULE {
            let text = format!("Subproject commit {}\n", file.oid.to_hex());
            return Ok(Rc::new(text.into_bytes()));
        }
        match repo.odb.read(&file.oid) {
            Ok(object) if object.kind == Kind::Blob => Ok(object.data),
            Err(ReadError::TooLarge) => Err(format!(
                "fatal: файл {} слишком велик для сравнения",
                file.oid.to_hex()
            )),
            _ => Err(format!("fatal: unable to read {}", file.oid.to_hex())),
        }
    }

    /// Начать новое сравнение.
    pub fn forget_opened(&mut self) {
        self.opened.clear();
    }

    /// Прочесть файл для поиска переименований.
    pub fn open(
        &mut self,
        repo: &mut Repo,
        path: &[u8],
        file: &File,
    ) -> Result<Rc<Vec<u8>>, String> {
        let text = self.text(repo, file)?;
        if text.len() as u64 > self.big {
            self.opened.insert((path.to_vec(), file.oid));
        }
        Ok(text)
    }

    pub fn is_binary(
        &mut self,
        repo: &mut Repo,
        path: &[u8],
        file: Option<&File>,
    ) -> Result<bool, String> {
        let class = self.class(repo, path, file);
        if let Some(known) = self.drivers.binary(&class) {
            return Ok(known);
        }
        let file = match file {
            Some(file) if file.mode != MODE_SUBMODULE => file,
            _ => return Ok(false),
        };
        if self.size(repo, file)? > self.big && !self.opened.contains(&(path.to_vec(), file.oid)) {
            return Ok(true);
        }
        let text = self.text(repo, file)?;
        Ok(text[..text.len().min(PROBE)].contains(&0))
    }
}
