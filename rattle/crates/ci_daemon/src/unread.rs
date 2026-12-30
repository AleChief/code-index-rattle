//! Непрочитанные файлы папки: сколько их папка ждёт и какие назвать в её состоянии.
//!
//! Правило оригинала: две минуты папка с непрочитанной правкой в ошибке, потом она отвечает по
//! прежней версии файла, а сам файл назван в `unread_files`, пока его не удастся прочитать.

use crate::ipc::UnreadFiles;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// Сколько папка ждёт файл. Столько же занимают частые повторы оригинала: 2 + 5 + 15 + 30 + 60.
const PATIENCE: Duration = Duration::from_secs(112);
/// Сколько файлов называть поимённо: состояние папки спрашивают перед каждым вызовом.
pub const MOST_NAMES: usize = 20;

struct Wait {
    since: Instant,
    /// Папка этого файла больше не ждёт.
    is_released: bool,
}

#[derive(Default)]
pub struct Unread {
    waits: BTreeMap<String, Wait>,
}

impl Unread {
    /// Запоминает, какие файлы не прочитаны сейчас: прочитанные из списка уходят, а ожидание
    /// остальных продолжается. Отдаёт те, которых папка с этой минуты не ждёт.
    pub fn update<'a>(
        &mut self,
        names: impl Iterator<Item = &'a String>,
        now: Instant,
    ) -> Vec<String> {
        let mut waits = BTreeMap::new();
        let mut released = Vec::new();
        for name in names {
            let mut wait = match self.waits.remove(name) {
                Some(wait) => wait,
                None => Wait {
                    since: now,
                    is_released: false,
                },
            };
            if !wait.is_released && now.saturating_duration_since(wait.since) >= PATIENCE {
                wait.is_released = true;
                released.push(name.clone());
            }
            waits.insert(name.clone(), wait);
        }
        self.waits = waits;
        released
    }

    /// Сколько файлов папка ещё ждёт. Не ноль — она не готова.
    pub fn waiting(&self) -> usize {
        let mut count = 0;
        for wait in self.waits.values() {
            count += usize::from(!wait.is_released);
        }
        count
    }

    /// Все непрочитанные: и те, которых папка ждёт, и те, без которых отвечает.
    pub fn list(&self) -> Option<UnreadFiles> {
        list(self.waits.keys())
    }
}

/// Список для состояния папки. `None` — всё прочитано.
pub fn list<'a>(names: impl Iterator<Item = &'a String>) -> Option<UnreadFiles> {
    let mut out = UnreadFiles::default();
    for name in names {
        if out.count < MOST_NAMES {
            out.paths.push(name.clone());
        }
        out.count += 1;
    }
    if out.count == 0 { None } else { Some(out) }
}
