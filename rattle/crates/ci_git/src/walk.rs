//! Обход истории в порядке `git log`: по времени коммита, новые раньше.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use crate::attr::Attrs;
use crate::clock::Meter;
use crate::failure::LATE;
use crate::oid::Oid;
use crate::pathspec::Pathspec;
use crate::repo::Repo;
use crate::treediff::Search;

/// Очередь коммитов. При равном времени первым идёт поставленный раньше.
struct Queue {
    waiting: BTreeMap<(Reverse<u64>, u64), Oid>,
    seen: BTreeSet<Oid>,
    added: u64,
}

impl Queue {
    fn new() -> Queue {
        Queue {
            waiting: BTreeMap::new(),
            seen: BTreeSet::new(),
            added: 0,
        }
    }

    fn add(&mut self, oid: Oid, time: u64) {
        if self.seen.insert(oid) {
            self.waiting.insert((Reverse(time), self.added), oid);
            self.added += 1;
        }
    }

    fn next(&mut self) -> Option<Oid> {
        let key = *self.waiting.keys().next()?;
        self.waiting.remove(&key)
    }
}

/// История одного коммита с отбором по пути.
pub struct Walk<'a> {
    queue: Queue,
    /// `None` — показывать всё.
    spec: Option<&'a Pathspec>,
    attrs: Option<Attrs>,
    meter: Meter,
}

impl<'a> Walk<'a> {
    /// Начать с коммита. Пустой отбор — показать всё.
    pub fn new(repo: &mut Repo, start: &Oid, spec: &'a Pathspec) -> Result<Walk<'a>, String> {
        let commit = match repo.commit(start) {
            Some(commit) => commit,
            None => return Err(format!("fatal: bad object {}", start.to_hex())),
        };
        let attrs = if spec.needs_attrs() {
            Some(Attrs::new(repo)?)
        } else {
            None
        };
        let mut queue = Queue::new();
        queue.add(*start, commit.time);
        let spec = if spec.is_empty() { None } else { Some(spec) };
        Ok(Walk {
            queue,
            spec,
            attrs,
            meter: Meter::new(repo.clock),
        })
    }

    /// Снять отбор по пути.
    pub fn show_all(&mut self) {
        self.spec = None;
    }

    /// Следующий коммит, который показал бы `git log`.
    pub fn next(&mut self, repo: &mut Repo) -> Result<Option<Oid>, String> {
        while let Some(oid) = self.queue.next() {
            // Чтение коммита — это распаковка: проверять срок надо чаще, чем в простых циклах.
            if self.meter.spend(1024) {
                return Err(LATE.to_string());
            }
            let commit = match repo.commit(&oid) {
                Some(commit) => commit,
                None => return Err(format!("fatal: bad object {}", oid.to_hex())),
            };
            let mut parents = commit.parents.clone();
            let mut shown = true;
            if let Some(spec) = self.spec {
                if parents.is_empty() {
                    shown = self.differs(repo, spec, None, &commit.tree)?;
                }
                for parent in commit.parents.iter() {
                    let tree = match repo.commit(parent) {
                        Some(parent) => parent.tree,
                        None => {
                            return Err(format!(
                                "error: Could not read {}\nfatal: cannot simplify commit {} (because of {})",
                                parent.to_hex(),
                                oid.to_hex(),
                                parent.to_hex()
                            ));
                        }
                    };
                    // Коммит ничего не изменил в отобранных путях по сравнению с
                    // одним из родителей: история пути идёт только через него.
                    if !self.differs(repo, spec, Some(&tree), &commit.tree)? {
                        parents = vec![*parent];
                        shown = false;
                        break;
                    }
                }
            }
            for parent in parents.iter() {
                match repo.commit(parent) {
                    Some(commit) => self.queue.add(*parent, commit.time),
                    None => {
                        return Err(format!(
                            "error: Could not read {}\nfatal: Failed to traverse parents of commit {}",
                            parent.to_hex(),
                            oid.to_hex()
                        ));
                    }
                }
            }
            if shown {
                return Ok(Some(oid));
            }
        }
        Ok(None)
    }

    fn differs(
        &mut self,
        repo: &mut Repo,
        spec: &Pathspec,
        old: Option<&Oid>,
        new: &Oid,
    ) -> Result<bool, String> {
        let mut search = Search {
            spec,
            attrs: self.attrs.as_mut(),
            quick: true,
            meter: Meter::new(repo.clock),
        };
        Ok(!search.run(repo, old, Some(new))?.is_empty())
    }
}

/// Первый коммит истории не новее `moment`: `git rev-list -1 --before=…`.
pub fn last_before(repo: &mut Repo, start: &Oid, moment: u64) -> Result<Option<Oid>, String> {
    let everything = Pathspec::default();
    let mut walk = Walk::new(repo, start, &everything)?;
    while let Some(oid) = walk.next(repo)? {
        if let Some(commit) = repo.commit(&oid) {
            if commit.time <= moment {
                return Ok(Some(oid));
            }
        }
    }
    Ok(None)
}
