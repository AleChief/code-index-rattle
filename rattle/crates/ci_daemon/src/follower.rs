//! Читатель индекса, который пишет другой процесс.

use crate::changes::{self, Stamp, Version};
use ci_base::hash::sha256_hex;
use ci_base::index::Index;
use std::io;
use std::sync::Arc;

pub struct Follower {
    root: String,
    index: Option<Arc<Index>>,
    version: Version,
    /// Вид обоих файлов при последнем чтении.
    stamps: Option<(Stamp, Option<Stamp>)>,
}

impl Follower {
    pub fn new(root: &str) -> Follower {
        Follower {
            root: root.to_string(),
            index: None,
            version: Version::default(),
            stamps: None,
        }
    }

    /// Индекс, который уже прочитан.
    pub fn current(&self) -> Option<Arc<Index>> {
        self.index.clone()
    }

    fn stamps(&self) -> Option<(Stamp, Option<Stamp>)> {
        let index = changes::stamp(changes::index_file(self.root.as_str()).as_str())?;
        let changes = changes::stamp(changes::changes_file(self.root.as_str()).as_str());
        Some((index, changes))
    }

    /// Прочитанный индекс, если в нём не попалась испорченная страница.
    fn sound(&self) -> Option<&Arc<Index>> {
        match &self.index {
            Some(index) if index.problem().is_none() => Some(index),
            _ => None,
        }
    }

    /// Свежий индекс и признак, что его содержимое сменилось. Прежний индекс остаётся
    /// годным: он держит свои файлы открытыми.
    ///
    /// # Ошибки
    ///
    /// Файла индекса нет или он не читается. Прежний индекс остаётся.
    pub fn follow(&mut self) -> io::Result<(Arc<Index>, bool)> {
        let stamps = self.stamps();
        let known = self.sound().cloned();
        let mut base = None;
        if let Some(index) = &known {
            if stamps.is_some() && stamps == self.stamps {
                return Ok((index.clone(), false));
            }
            base = index.base();
        }
        let loaded = changes::open(self.root.as_str(), base)?;
        let is_same = known.is_some()
            && (loaded.version == self.version || loaded.from.as_ref() == Some(&self.version));
        let index = Arc::new(loaded.index);
        self.index = Some(index.clone());
        self.version = loaded.version;
        self.stamps = stamps;
        Ok((index, !is_same))
    }
}

/// Отстаёт ли индекс демона `theirs` от своего `ours`: у какого-то файла у демона не то,
/// что было у себя, и не то, что лежит на диске сейчас. Читаются только такие файлы.
pub fn is_behind(ours: &Index, theirs: &Index, root: &str) -> bool {
    let own: Vec<(&str, &str)> = ours
        .files
        .iter()
        .map(|file| (file.path.as_str(), file.content_hash.as_str()))
        .collect();
    let daemon: Vec<(&str, &str)> = theirs
        .files
        .iter()
        .map(|file| (file.path.as_str(), file.content_hash.as_str()))
        .collect();
    lags(&own, &daemon, |path| {
        std::fs::read(format!("{root}/{path}"))
            .ok()
            .map(|bytes| sha256_hex(&bytes))
    })
}

/// Списки `(путь, сумма)` отсортированы по пути. `disk` — сумма файла на диске сейчас или
/// `None`, если его нет. Демон отстаёт, если у файла его запись расходится со своей и при этом
/// не совпадает с диском: тогда своя может быть новее. Файл, которого у себя нет, а у демона
/// есть, отстаёт, если на диске его уже нет.
pub fn lags(
    own: &[(&str, &str)],
    daemon: &[(&str, &str)],
    mut disk: impl FnMut(&str) -> Option<String>,
) -> bool {
    let (mut i, mut j) = (0, 0);
    while i < own.len() || j < daemon.len() {
        let order = match (own.get(i), daemon.get(j)) {
            (Some(a), Some(b)) => a.0.cmp(b.0),
            (Some(_), None) => std::cmp::Ordering::Less,
            _ => std::cmp::Ordering::Greater,
        };
        match order {
            std::cmp::Ordering::Equal => {
                let ((path, mine), (_, theirs)) = (own[i], daemon[j]);
                if mine != theirs && disk(path).as_deref() != Some(theirs) {
                    return true;
                }
                i += 1;
                j += 1;
            }
            std::cmp::Ordering::Less => {
                if disk(own[i].0).is_some() {
                    return true;
                }
                i += 1;
            }
            std::cmp::Ordering::Greater => {
                if disk(daemon[j].0).is_none() {
                    return true;
                }
                j += 1;
            }
        }
    }
    false
}
