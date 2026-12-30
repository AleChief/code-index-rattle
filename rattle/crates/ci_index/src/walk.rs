//! Обход папки без чтения содержимого. Соответствует `Indexer::collect_entries`.

use crate::config::Settings;
use crate::kinds::{self, Kind};
use crate::{Problem, clock, repo_language};
use std::fs::DirEntry;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::SystemTime;

/// Столько каталогов обходит один поток. Если их больше, остальные делят между собой несколько:
/// у большой конфигурации 1С каталогов десятки тысяч, а обхода ждёт каждый ответ.
const FEW_DIRS: usize = 512;
/// Больше потоков обходу не нужно: демон не должен занимать всю машину.
const MOST_THREADS: usize = 4;
/// Столько каталогов поток берёт за раз.
const PORTION: usize = 16;

#[derive(Debug, Clone)]
pub struct Found {
    /// Путь на диске: имя может не быть UTF-8.
    pub full: PathBuf,
    /// Путь в индексе.
    pub path: String,
    pub kind: Kind,
    pub size: u64,
    pub mtime: i64,
    /// Когда менялось содержимое или свойства файла (ctime), секунды. Подставить это время, в
    /// отличие от `mtime`, нельзя: по нему видна и замена с прежними размером и временем.
    pub changed_at: i64,
    /// Читать, даже если размер и время прежние: так решил тот, кто смотрел `changed_at`.
    pub must_read: bool,
}

impl Found {
    /// Тот же файл с нынешними размером и временем.
    pub fn again(&self) -> Found {
        let mut out = self.clone();
        if let Ok(meta) = std::fs::symlink_metadata(&self.full) {
            if meta.is_file() {
                out.size = meta.len();
                out.mtime = time_of(&meta);
                out.changed_at = meta.ctime();
            }
        }
        out
    }
}

fn time_of(meta: &std::fs::Metadata) -> i64 {
    match meta.modified() {
        Ok(time) => clock::seconds(time),
        Err(_) => 0,
    }
}

/// Файл выгрузки 1С, которого индекс не берёт: опись, двоичный макет, XML сверх предела.
/// Поиску он не нужен, но данные 1С строятся и по нему.
#[derive(Debug, Clone, PartialEq, PartialOrd, Eq, Ord)]
pub struct Aside {
    pub path: String,
    pub size: u64,
    pub time: Option<SystemTime>,
}

pub struct Walk {
    /// По возрастанию `path`, без повторов.
    pub files: Vec<Found>,
    /// Места, которые не удалось прочитать: что под ними, неизвестно.
    pub unreadable: Vec<Problem>,
    /// Сколько текстов не взято из-за размера.
    pub too_big: usize,
    /// По возрастанию `path`.
    pub aside: Vec<Aside>,
    /// Сколько потоков обходили папку: во столько раз дольше работал процессор.
    pub threads: usize,
}

/// Файл или каталог успел исчезнуть либо смениться другим — это не ошибка.
pub fn is_gone(error: &io::Error) -> bool {
    match error.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory | io::ErrorKind::IsADirectory => {
            true
        }
        _ => false,
    }
}

struct Dir {
    full: PathBuf,
    path: String,
}

/// Что нашёл один поток.
#[derive(Default)]
struct Part {
    files: Vec<Found>,
    unreadable: Vec<Problem>,
    too_big: usize,
    aside: Vec<Aside>,
}

impl Part {
    /// Каталог, который не прочитался, соседям не мешает.
    fn visit(&mut self, dir: Dir, settings: &Settings, stack: &mut Vec<Dir>) {
        if let Err(error) = scan(&dir, settings, stack, self) {
            if !is_gone(&error) {
                self.unreadable.push(Problem {
                    path: dir.path,
                    message: error.to_string(),
                });
            }
        }
    }

    fn join(&mut self, mut other: Part) {
        self.files.append(&mut other.files);
        self.unreadable.append(&mut other.unreadable);
        self.too_big += other.too_big;
        self.aside.append(&mut other.aside);
    }
}

/// Каталоги, которыми потоки делятся. Поток, который сейчас читает каталог, может найти в нём
/// новые, поэтому пустая очередь - ещё не конец.
struct Queue {
    dirs: Vec<Dir>,
    /// Сколько потоков читают каталоги.
    busy: usize,
}

struct Shared {
    queue: Mutex<Queue>,
    changed: Condvar,
    /// Сколько потоков остались без работы.
    idle: AtomicUsize,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        match self.queue.lock() {
            Ok(queue) => queue,
            Err(error) => error.into_inner(),
        }
    }

    /// Следующие каталоги; пусто - обход закончен.
    fn take(&self) -> Vec<Dir> {
        let mut queue = self.lock();
        while queue.dirs.is_empty() && queue.busy > 0 {
            self.idle.fetch_add(1, Ordering::SeqCst);
            queue = match self.changed.wait(queue) {
                Ok(queue) => queue,
                Err(error) => error.into_inner(),
            };
            self.idle.fetch_sub(1, Ordering::SeqCst);
        }
        let left = queue.dirs.len().saturating_sub(PORTION);
        let portion = queue.dirs.split_off(left);
        if !portion.is_empty() {
            queue.busy += 1;
        }
        portion
    }

    fn give(&self, mut dirs: Vec<Dir>) {
        self.lock().dirs.append(&mut dirs);
        self.changed.notify_all();
    }

    fn finish(&self) {
        let mut queue = self.lock();
        queue.busy = queue.busy.saturating_sub(1);
        drop(queue);
        self.changed.notify_all();
    }

    /// Поток идёт вглубь сам и делится найденным, только когда кому-то нечего делать: иначе
    /// потоки больше ждут друг друга, чем читают.
    fn work(&self, settings: &Settings) -> Part {
        let mut part = Part::default();
        loop {
            let mut stack = self.take();
            if stack.is_empty() {
                return part;
            }
            while let Some(dir) = stack.pop() {
                part.visit(dir, settings, &mut stack);
                if stack.len() > 1 && self.idle.load(Ordering::SeqCst) > 0 {
                    self.give(stack.split_off(stack.len() / 2));
                }
            }
            self.finish();
        }
    }
}

/// Обходит `dirs` со всем, что под ними, в `threads` потоков вместе с этим. Поток, который не
/// запустился, не беда: каталоги разберут остальные.
fn spread(dirs: Vec<Dir>, settings: &Settings, threads: usize, part: &mut Part) {
    let shared = Shared {
        queue: Mutex::new(Queue { dirs, busy: 0 }),
        changed: Condvar::new(),
        idle: AtomicUsize::new(0),
    };
    let shared = &shared;
    std::thread::scope(|scope| {
        let mut helpers = Vec::new();
        for _ in 1..threads {
            let builder = std::thread::Builder::new().name("walk".to_string());
            if let Ok(helper) = builder.spawn_scoped(scope, move || shared.work(settings)) {
                helpers.push(helper);
            }
        }
        part.join(shared.work(settings));
        for helper in helpers {
            if let Ok(found) = helper.join() {
                part.join(found);
            }
        }
    });
}

fn most_threads() -> usize {
    match std::thread::available_parallelism() {
        Ok(count) => count.get().min(MOST_THREADS),
        Err(_) => 1,
    }
}

/// По символическим ссылкам обход не ходит, поэтому зациклиться не может.
/// Нечитаемый корень — ошибка, нечитаемый подкаталог попадает в `unreadable`.
pub fn walk(root: &str, settings: &Settings) -> io::Result<Walk> {
    let mut part = Part::default();
    let mut stack = Vec::new();
    // Имя самого корня не проверяется: репозиторий может называться `build`.
    let top = Dir {
        full: PathBuf::from(root),
        path: String::new(),
    };
    if let Err(error) = scan(&top, settings, &mut stack, &mut part) {
        return Err(io::Error::new(error.kind(), format!("{root}: {error}")));
    }
    let mut threads = 1;
    let mut count = 1;
    while let Some(dir) = stack.pop() {
        part.visit(dir, settings, &mut stack);
        count += 1;
        if count >= FEW_DIRS && !stack.is_empty() {
            threads = most_threads();
            spread(std::mem::take(&mut stack), settings, threads, &mut part);
        }
    }
    let Part {
        files: mut candidates,
        mut unreadable,
        too_big,
        mut aside,
    } = part;
    // Потоки находят файлы в разном порядке, а ответ должен быть один.
    unreadable.sort_by(|a: &Problem, b: &Problem| {
        a.path.cmp(&b.path).then_with(|| a.message.cmp(&b.message))
    });
    // Два имени могут дать один путь (не UTF-8, `\` в имени): остаётся последнее.
    candidates
        .sort_by(|a: &Found, b: &Found| a.path.cmp(&b.path).then_with(|| a.full.cmp(&b.full)));
    let mut files: Vec<Found> = Vec::new();
    for found in candidates {
        let repeats = match files.last() {
            Some(last) => last.path == found.path,
            None => false,
        };
        if repeats {
            files.pop();
        } else if settings.max_files > 0 && files.len() as u64 >= settings.max_files {
            break;
        }
        files.push(found);
    }
    settle_headers(root, settings, &mut files);
    aside.sort();
    Ok(Walk {
        files,
        unreadable,
        too_big,
        aside,
        threads,
    })
}

/// Путь в индексе: `\` в имени становится `/`.
fn place_of(dir: &str, name: &str) -> String {
    let mut path = String::with_capacity(dir.len() + 1 + name.len());
    if !dir.is_empty() {
        path.push_str(dir);
        path.push('/');
    }
    if name.contains('\\') {
        path.push_str(name.replace('\\', "/").as_str());
    } else {
        path.push_str(name);
    }
    path
}

/// Один каталог: подкаталоги — в `stack`, остальное — в `part`. Имя, о котором ОС ничего не
/// говорит, попадает в `unreadable`: соседи по папке в этом не виноваты.
/// Ошибка посреди каталога оставляет уже найденное.
fn scan(dir: &Dir, settings: &Settings, stack: &mut Vec<Dir>, part: &mut Part) -> io::Result<()> {
    for entry in std::fs::read_dir(&dir.full)? {
        let entry = entry?;
        let raw = entry.file_name();
        let path = place_of(dir.path.as_str(), &raw.to_string_lossy());
        let kind = match entry.file_type() {
            Ok(kind) => kind,
            Err(error) if is_gone(&error) => continue,
            Err(error) => {
                part.unreadable.push(Problem {
                    path,
                    message: error.to_string(),
                });
                continue;
            }
        };
        if kind.is_dir() {
            let excluded = match raw.to_str() {
                Some(name) => kinds::is_excluded_dir(name, &settings.exclude_dirs),
                None => false,
            };
            if !excluded {
                stack.push(Dir {
                    full: entry.path(),
                    path,
                });
            }
        } else if kind.is_file() && !is_excluded_file(raw.to_str(), settings) {
            match inspect(&entry, path.clone(), settings, part) {
                Ok(Some(found)) => part.files.push(found),
                Ok(None) => {}
                Err(error) => part.unreadable.push(Problem {
                    path,
                    message: error.to_string(),
                }),
            }
        }
    }
    Ok(())
}

/// Шаблоны сверяются с именем файла, а не с путём.
fn is_excluded_file(name: Option<&str>, settings: &Settings) -> bool {
    match name {
        Some(name) => settings.exclude_files.is_match(name),
        None => false,
    }
}

/// Влияет ли файл выгрузки на данные 1С: то же правило, что у отпечатка в `ci_bsl`.
fn is_dump_file(path: &str) -> bool {
    let name = Path::new(path);
    if name.file_stem().and_then(|stem| stem.to_str()) == Some("Template") {
        return true;
    }
    let extension = kinds::extension(path).to_lowercase();
    ["xml", "mdo", "form", "rights", "dcs", "bsl"].contains(&extension.as_str())
}

fn note_aside(path: String, meta: &std::fs::Metadata, aside: &mut Vec<Aside>) {
    aside.push(Aside {
        path,
        size: meta.len(),
        time: meta.modified().ok(),
    });
}

fn inspect(
    entry: &DirEntry,
    path: String,
    settings: &Settings,
    part: &mut Part,
) -> io::Result<Option<Found>> {
    let kind = kinds::categorize(path.as_str(), &settings.extra_text_extensions);
    if kind == Kind::Binary && !is_dump_file(path.as_str()) {
        return Ok(None);
    }
    // По имени в открытом каталоге: весь путь от корня ядро заново не проходит.
    let meta = match entry.metadata() {
        Ok(meta) => meta,
        Err(error) if is_gone(&error) => return Ok(None),
        Err(error) => return Err(error),
    };
    if !meta.is_file() {
        return Ok(None);
    }
    let size = meta.len();
    if kind == Kind::Binary {
        note_aside(path, &meta, &mut part.aside);
        return Ok(None);
    }
    let full = entry.path();
    if kind == Kind::Text
        && !kinds::size_allowed(&full, path.as_str(), size, settings.max_text_size)
    {
        part.too_big += 1;
        if is_dump_file(path.as_str()) {
            note_aside(path, &meta, &mut part.aside);
        }
        return Ok(None);
    }
    Ok(Some(Found {
        full,
        path,
        kind,
        size,
        mtime: time_of(&meta),
        changed_at: meta.ctime(),
        must_read: false,
    }))
}

/// `.h` в папке на C++ — заголовок C++. Язык папки ищется, только если `.h` есть.
fn settle_headers(root: &str, settings: &Settings, files: &mut Vec<Found>) {
    let mut headers = Vec::new();
    let mut at = 0;
    while at < files.len() {
        if kinds::extension(files[at].path.as_str()) == "h" {
            headers.push(at);
        }
        at += 1;
    }
    if headers.is_empty() {
        return;
    }
    let is_cpp = match &settings.repo_language {
        Some(language) => language.as_str() == "cpp",
        None => repo_language::detect_language(root) == Some("cpp"),
    };
    if is_cpp {
        for at in headers {
            files[at].kind = Kind::Code("cpp");
        }
    }
}

/// Лежит ли путь в одном из непрочитанных мест.
pub fn is_under(path: &str, unreadable: &[Problem]) -> bool {
    for place in unreadable {
        if let Some(rest) = path.strip_prefix(place.path.as_str()) {
            if rest.is_empty() || rest.starts_with('/') {
                return true;
            }
        }
    }
    false
}
