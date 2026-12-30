//! История, которую показал бы `git log`, вместе с настройкой `log.follow`.

use crate::oid::Oid;
use crate::patch::Differ;
use crate::pathspec::{LITERAL, Pathspec, TOP};
use crate::repo::Repo;
use crate::walk::Walk;

/// Путь, за переименованиями которого следит `git log --follow`.
struct Follow {
    spec: Pathspec,
    differ: Differ,
    shows_root: bool,
}

pub struct History<'a> {
    walk: Walk<'a>,
    follow: Option<Follow>,
}

impl<'a> History<'a> {
    pub fn new(repo: &mut Repo, start: &Oid, spec: &'a Pathspec) -> Result<History<'a>, String> {
        let mut walk = Walk::new(repo, start, spec)?;
        // Настройка действует, если путь один и в нём нет особых условий.
        let is_plain = spec.items.len() == 1 && spec.items[0].magic & !(TOP | LITERAL) == 0;
        if !is_plain || repo.config.flag("log.follow") != Some(true) {
            return Ok(History { walk, follow: None });
        }
        walk.show_all();
        let follow = Follow {
            spec: spec.clone(),
            differ: Differ::new(repo)?,
            shows_root: repo.config.flag("log.showroot") != Some(false),
        };
        Ok(History {
            walk,
            follow: Some(follow),
        })
    }

    pub fn next(&mut self, repo: &mut Repo) -> Result<Option<Oid>, String> {
        while let Some(oid) = self.walk.next(repo)? {
            let is_shown = match &mut self.follow {
                Some(follow) => follow.shows(repo, &oid)?,
                None => true,
            };
            if is_shown {
                return Ok(Some(oid));
            }
        }
        Ok(None)
    }
}

impl Follow {
    /// Менял ли коммит путь. Слияния git в этом режиме не показывает.
    fn shows(&mut self, repo: &mut Repo, oid: &Oid) -> Result<bool, String> {
        let commit = match repo.commit(oid) {
            Some(commit) => commit,
            None => return Err(format!("fatal: bad object {}", oid.to_hex())),
        };
        if commit.parents.len() > 1 || (commit.parents.is_empty() && !self.shows_root) {
            return Ok(false);
        }
        let old = match commit.parents.first() {
            Some(parent) => match repo.commit(parent) {
                Some(parent) => Some(parent.tree),
                None => return Err(format!("fatal: bad object {}", parent.to_hex())),
            },
            None => None,
        };
        self.differ
            .follow(repo, old.as_ref(), &commit.tree, &mut self.spec)
    }
}
