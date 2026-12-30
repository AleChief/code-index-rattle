//! Недавние правки: можно ли ответить по прошлой сверке, не обходя папку заново.

use crate::keeper::Pending;
use std::collections::BTreeSet;
use std::os::unix::fs::MetadataExt;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Часы файловой системы идут шагами до 10 мс: две правки за один шаг по времени не различить.
const CLOCK_STEP: Duration = Duration::from_millis(20);
/// О стольких файлах, изменённых последними, и об их папках каждый запрос спрашивает отдельно.
const MOST_FILES: usize = 32;

/// Файл, который недавно меняли, или его папка, и какими они были перед последней сверкой. Меняют
/// чаще всего одно и то же, а спросить о десятке файлов в тысячи раз быстрее, чем обойти папку.
#[derive(Debug, Clone)]
struct Mark {
    path: String,
    /// Размер, время содержимого и время свойств; `None` - файла нет.
    state: Option<[i64; 5]>,
    /// Файл менялся только что: следующая правка могла бы получить то же самое время.
    is_doubtful: bool,
}

impl Mark {
    fn new(path: String) -> Mark {
        let state = state_of(path.as_str());
        let is_doubtful = match state {
            Some([_, _, _, seconds, nanoseconds]) => is_recent(seconds, nanoseconds),
            None => false,
        };
        Mark {
            path,
            state,
            is_doubtful,
        }
    }

    /// Точно ли файл с тех пор не трогали.
    fn holds(&self) -> bool {
        !self.is_doubtful && state_of(self.path.as_str()) == self.state
    }
}

fn state_of(path: &str) -> Option<[i64; 5]> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    Some([
        meta.size() as i64,
        meta.mtime(),
        meta.mtime_nsec(),
        meta.ctime(),
        meta.ctime_nsec(),
    ])
}

fn is_recent(seconds: i64, nanoseconds: i64) -> bool {
    let changed = Duration::new(
        u64::try_from(seconds).unwrap_or(0),
        u32::try_from(nanoseconds).unwrap_or(0),
    );
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(now) => now < changed.saturating_add(CLOCK_STEP),
        Err(_) => true,
    }
}

/// Отметки одной папки. Копия дешёвая.
#[derive(Debug, Clone, Default)]
pub struct Marks {
    list: Arc<Vec<Mark>>,
}

impl Marks {
    pub fn new(paths: Vec<String>) -> Marks {
        Marks {
            list: Arc::new(paths.into_iter().map(Mark::new).collect()),
        }
    }

    /// Точно ли ни один файл с тех пор не трогали.
    pub fn hold(&self) -> bool {
        self.list.iter().all(Mark::holds)
    }

    /// Те же файлы, какими они стали сейчас. Снимается до сверки: правка, сделанная во время неё,
    /// должна остаться заметной.
    pub fn again(&self) -> Marks {
        Marks::new(
            self.list
                .iter()
                .map(|mark: &Mark| mark.path.clone())
                .collect(),
        )
    }

    /// Отметки вместе с файлами, которые сейчас будут прочитаны, и их папками: новый файл обычно
    /// появляется рядом с правленными. Прежние остаются прежними: правка, которой эта сверка не
    /// видела, будет заметна.
    pub fn with(&self, root: &str, pending: &Pending) -> Marks {
        let mut places = BTreeSet::new();
        for (path, _, _) in pending.files.iter().take(MOST_FILES) {
            places.insert(format!("{root}/{path}"));
            places.insert(match path.rfind('/') {
                Some(at) => format!("{root}/{}", &path[..at]),
                None => root.to_string(),
            });
        }
        let kept: Vec<Mark> = self
            .list
            .iter()
            .filter(|mark: &&Mark| !places.contains(mark.path.as_str()))
            .take(MOST_FILES)
            .cloned()
            .collect();
        let mut list: Vec<Mark> = places.into_iter().map(Mark::new).collect();
        list.extend(kept);
        Marks {
            list: Arc::new(list),
        }
    }
}
