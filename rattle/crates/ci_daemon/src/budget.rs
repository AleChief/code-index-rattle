//! Сколько процессора все папки вместе тратят на сверки без просьб.

use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

/// Папка, о которой недавно спрашивали или которую меняли, сверяется часто, остальные — редко:
/// на запрос `/path-status` папка сверяется отдельно.
const HOT_INTERVAL: Duration = Duration::from_secs(1);
const COLD_INTERVAL: Duration = Duration::from_secs(30);
/// Во сколько раз пауза длиннее всех сверок того же вида, взятых вместе: и горячим папкам, и
/// остальным достаётся не больше 1/20 ядра, сколько бы их ни было.
const SHARE: u32 = 20;
/// И во сколько раз она длиннее собственной сверки, если папка не горячая.
const COLD_SHARE: u32 = 200;

struct Folder {
    root: String,
    is_hot: bool,
    cost: Duration,
}

/// Общий на весь демон.
pub struct Budget {
    folders: Mutex<Vec<Folder>>,
}

impl Default for Budget {
    fn default() -> Budget {
        Budget::new()
    }
}

impl Budget {
    pub fn new() -> Budget {
        Budget {
            folders: Mutex::new(Vec::new()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Folder>> {
        match self.folders.lock() {
            Ok(folders) => folders,
            Err(error) => error.into_inner(),
        }
    }

    /// Запоминает, что сверка папки заняла `cost`, и говорит, когда начать следующую.
    pub fn interval(&self, root: &str, is_hot: bool, cost: Duration) -> Duration {
        let mut folders = self.lock();
        let mut total = cost;
        let mut is_known = false;
        for folder in folders.iter_mut() {
            if folder.root.as_str() == root {
                folder.is_hot = is_hot;
                folder.cost = cost;
                is_known = true;
            } else if folder.is_hot == is_hot {
                total = total.saturating_add(folder.cost);
            }
        }
        if !is_known {
            folders.push(Folder {
                root: root.to_string(),
                is_hot,
                cost,
            });
        }
        let shared = total.saturating_mul(SHARE);
        if is_hot {
            return shared.max(HOT_INTERVAL);
        }
        shared
            .max(cost.saturating_mul(COLD_SHARE))
            .max(COLD_INTERVAL)
    }

    /// Папку больше не сверяют.
    pub fn forget(&self, root: &str) {
        self.lock()
            .retain(|folder: &Folder| folder.root.as_str() != root);
    }
}
