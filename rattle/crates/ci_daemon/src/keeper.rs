//! Писатель индекса одной папки: сверяет её с диском, обновляет индекс и сохраняет его.
//!
//! Между сохранениями изменения лежат в отдельном файле (`changes`), поэтому на диске всегда
//! есть всё, что известно писателю, и обрыв в любой момент ничего не теряет.

use crate::changes::{self, Placed, Version};
use crate::extra::{Extra, Outside};
use crate::human;
use crate::lock::Lock;
use crate::log;
use ci_base::hash::sha256_hex;
use ci_base::index::{Changes, Index};
use ci_base::info::FileInfo;
use ci_base::segment::Segment;
use ci_index::config::Settings;
use ci_index::walk::{self, Aside, Found, Walk};
use ci_index::{Options, Problem, RefreshStats};
use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

/// Чаще этого индекс целиком не пишется (Р19): до тех пор хватает файла изменений.
const SAVE_INTERVAL: Duration = Duration::from_secs(30);
/// Файл изменений перерос себя: столько файлов и ещё восьмая часть индекса.
const MANY_FILES: usize = 64;
/// То же по объёму содержимого.
const MANY_BYTES: usize = 8 * 1024 * 1024;
/// Неудавшаяся запись повторяется не раньше этого срока, и пауза во столько раз длиннее самой
/// записи: на переполненном диске большой индекс пишется долго и напрасно.
const RETRY_TIME: Duration = Duration::from_secs(5);
const RETRY_SHARE: u32 = 20;
/// Байт за миллисекунду: 50 МБ/с.
const SAVE_SPEED: u64 = 50_000;
/// Время в индексе — целые секунды. Файлу, изменённому прямо перед чтением, верить нельзя:
/// следующая правка могла не сдвинуть его время. Тот же запас у `ci_index`.
const RACY_SECONDS: i64 = 2;
/// То же для ctime: его ставит ядро, и отстаёт оно от часов не больше чем на такт.
const LATE_SECONDS: i64 = 1;
const NOT_HERE: &str = "индекс не сохранён: его папку удалили или заменили";

/// Файл на диске, которого в индексе нет: двоичный или выключенный настройкой.
struct Skipped {
    path: String,
    size: u64,
    mtime: i64,
    /// Когда обход его видел.
    seen_at: i64,
    /// Хеш содержимого, если время файла ещё не наступило, иначе пусто.
    hash: String,
}

/// Настройки проекта, которые действуют.
struct Applied {
    /// `.code-index/config.json`, из которого они взяты; `None` — его нет.
    config: Option<String>,
    settings: Settings,
    problems: Vec<Problem>,
}

/// Папка, какой её увидела сверка.
/// О негодном шаблоне в настройках говорит тот же список, но это не файл папки.
const PROJECT_CONFIG: &str = ".code-index/config.json";

struct Seen {
    walk: Walk,
    /// Настройки, прочитанные до обхода: сменившиеся позже заметит следующая сверка.
    applied: Arc<Applied>,
    /// Когда обход начат.
    began: i64,
}

fn now() -> i64 {
    ci_index::clock::seconds(SystemTime::now())
}

/// Хеш содержимого. `None` — файл не читается.
fn hash_of(file: &Found) -> Option<String> {
    match std::fs::read(&file.full) {
        Ok(bytes) => Some(sha256_hex(&bytes)),
        Err(_) => None,
    }
}

/// Что изменилось на диске.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Pending {
    /// Изменённые, новые и удалённые файлы с их временем: `(путь, размер, mtime)`.
    /// У удалённых размер −1.
    pub files: Vec<(String, i64, i64)>,
    /// Файлы, которые изменились прямо перед прошлым чтением: возможно, и после него.
    pub doubtful: usize,
    /// Сменились настройки проекта: сверить надо всё.
    pub is_forced: bool,
    /// Сменилось то, чего в индексе нет, а данные языка от него зависят: пересчитать надо
    /// только их.
    pub is_extra: bool,
}

impl Pending {
    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && self.doubtful == 0 && !self.is_forced && !self.is_extra
    }

    /// Изменённые и новые файлы с их временем, без удалённых: о тех серверам говорят, только
    /// когда индекс обновлён.
    pub fn present(&self) -> Vec<(String, i64)> {
        let mut out = Vec::new();
        for (path, size, mtime) in &self.files {
            if *size >= 0 {
                out.push((path.clone(), *mtime));
            }
        }
        out
    }
}

pub struct Keeper {
    root: String,
    options: Options,
    /// Есть, только если писать индекс поручено этому процессу.
    lock: Option<Lock>,
    /// `None` — выгружен из памяти, на диске всё есть.
    index: Option<Arc<Index>>,
    /// Записи индекса без содержимого: их хватает, чтобы заметить изменение.
    known: Vec<Arc<FileInfo>>,
    /// Без этого списка каждая сверка считала бы такие файлы новыми.
    skipped: Vec<Skipped>,
    /// Файлы, которых не знал индекс при последней сверке.
    unknown: Vec<Skipped>,
    /// Файлы выгрузки 1С вне индекса: при последнем обновлении и при последней сверке.
    aside: Vec<Aside>,
    aside_seen: Vec<Aside>,
    /// Места вне обхода, от которых зависят данные языка. `None` — таких данных нет.
    outside: Option<Outside>,
    /// Данные языка строились, пока папка менялась: их надо посчитать ещё раз.
    is_mixed: bool,
    /// `.code-index/config.json`, с которым построен индекс.
    config: Option<String>,
    /// Последние годные настройки. `None` — ещё не читались.
    applied: Option<Arc<Applied>>,
    /// Негодный `config.json`, о котором журнал уже знает.
    refused: Option<String>,
    /// Начало обхода, после которого содержимое всех файлов известно. 0 — такого ещё не было.
    trusted: i64,
    /// Обход последней сверки, если она нашла изменения: обновление второй раз не обходит.
    found: Option<Seen>,
    /// Что лежит на диске.
    version: Version,
    placed: Placed,
    /// Почему последняя запись не удалась.
    trouble: String,
    /// Когда она не удалась; `None` — удалась.
    failed: Option<Instant>,
    /// Есть ли изменения с записи самого индекса.
    has_changes: bool,
    /// Индекс в памяти новее файлов.
    is_unsaved: bool,
    /// Индекса на диске ещё нет, он чужой или изменений много: сохранить надо целиком.
    needs_full: bool,
    saved: Option<Instant>,
    save_cost: Duration,
    /// Сколько потоков обходили папку последний раз.
    threads: usize,
    /// Непрочитанное, о котором журнал уже знает.
    problems: Vec<Problem>,
    /// Пути из `problems`. Права меняются, не трогая ни размера, ни времени, поэтому такие
    /// файлы пробуются при каждой сверке.
    unreadable: BTreeSet<String>,
    /// Что не прочитано сейчас: новые и изменённые файлы и закрытые папки. В индексе их прежняя
    /// версия.
    unread: BTreeSet<String>,
    /// Что сделало последнее построение или обновление.
    stats: RefreshStats,
}

/// `config.json` проекта, `None` — его нет. Вместо нечитаемого — пустой: он тоже негоден.
pub(crate) fn project_config(root: &str) -> Option<String> {
    let path = ci_base::paths::repo_file(root, "config.json");
    match ci_index::config::read_regular(path.as_str()) {
        Ok(text) => Some(text),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(_) => Some(String::new()),
    }
}

/// Менялся ли файл прямо перед чтением.
fn is_recent(info: &FileInfo) -> bool {
    let read_at = ci_index::clock::parse(info.indexed_at.as_str()).unwrap_or(0);
    info.mtime >= read_at - RACY_SECONDS
}

/// Перерос ли слой изменений отдельный файл.
fn has_many(layer: &Changes, total: usize) -> bool {
    let count = layer.files.len() + layer.removed.len();
    if count >= MANY_FILES {
        return count > total / 8;
    }
    let mut bytes = 0;
    for entry in &layer.files {
        bytes += entry.content.len();
    }
    bytes > MANY_BYTES
}

fn placed(root: &str) -> Placed {
    Placed::of(
        changes::index_file(root).as_str(),
        changes::changes_file(root).as_str(),
    )
}

impl Keeper {
    pub fn new(root: &str, options: Options, lock: Option<Lock>) -> Keeper {
        Keeper {
            root: root.to_string(),
            options,
            lock,
            index: None,
            known: Vec::new(),
            skipped: Vec::new(),
            unknown: Vec::new(),
            aside: Vec::new(),
            aside_seen: Vec::new(),
            outside: None,
            is_mixed: false,
            config: None,
            applied: None,
            refused: None,
            trusted: 0,
            found: None,
            version: Version::default(),
            placed: Placed::default(),
            trouble: String::new(),
            failed: None,
            has_changes: false,
            is_unsaved: false,
            needs_full: false,
            saved: None,
            save_cost: Duration::ZERO,
            threads: 1,
            problems: Vec::new(),
            unreadable: BTreeSet::new(),
            unread: BTreeSet::new(),
            stats: RefreshStats::default(),
        }
    }

    /// Что сделало последнее построение или обновление. У построенного все файлы новые.
    pub fn stats(&self) -> &RefreshStats {
        &self.stats
    }

    /// Файлы, которые обход видит, а индекс не берёт: двоичные и выключенные настройкой.
    pub fn skipped(&self) -> usize {
        self.skipped.len()
    }

    /// Что не удалось прочитать при последнем проходе.
    pub fn problems(&self) -> &[Problem] {
        self.problems.as_slice()
    }

    /// Чего индекс не знает, потому что оно не читается.
    pub fn unread(&self) -> &BTreeSet<String> {
        &self.unread
    }

    pub fn root(&self) -> &str {
        self.root.as_str()
    }

    /// Данные языка построены или сверены: сверка следит и за местами, от которых они зависят.
    pub fn watch_extra(&mut self, extra: &Extra, index: &Index) {
        self.outside = extra.outside(index);
        self.is_mixed = !extra.is_settled();
    }

    /// Прежние данные языка подошли, но времена файлов за их пределами могли смениться. Второй
    /// раз уточнять данные незачем: файл, который не читается, расходится с индексом всегда.
    pub fn confirm_extra(&mut self, extra: &Extra, index: &Index) {
        self.outside = extra.outside(index);
        self.is_mixed = false;
    }

    fn is_extra_stale(&self) -> bool {
        match &self.outside {
            Some(outside) => self.is_mixed || outside.is_changed(),
            None => false,
        }
    }

    pub fn is_writer(&self) -> bool {
        self.lock.is_some()
    }

    /// Право писать досталось от другого процесса: что он успел записать, неизвестно.
    pub fn become_writer(&mut self, lock: Lock) {
        self.lock = Some(lock);
        self.version = Version::default();
        self.placed = placed(self.root.as_str());
        self.is_unsaved = true;
        self.needs_full = true;
    }

    /// Писал ли этот процесс индекс, папки которого больше нет на месте: её удалили или
    /// подменили, одну или вместе с репозиторием. То, что лежит там теперь, не наше.
    pub fn is_displaced(&self) -> bool {
        !self.may_write()
    }

    /// Проверяет, цело ли на диске записанное раньше.
    fn check_place(&mut self) {
        let Some(lock) = &self.lock else {
            return;
        };
        if !lock.is_in_place() {
            log::warn(format!(
                "[{}] папку индекса удалили или заменили: прежний индекс в неё не пишется",
                self.root
            ));
            self.release();
        } else if placed(self.root.as_str()) != self.placed {
            log::warn(format!(
                "[{}] файлы индекса удалили или изменили; записываю их заново",
                self.root
            ));
            self.placed = placed(self.root.as_str());
            if self.index.is_none() {
                // В памяти индекса нет, а то, что лежит на диске теперь, никто не сверял.
                self.trusted = 0;
                if self.load() {
                    return;
                }
            }
        } else {
            return;
        }
        self.is_unsaved = true;
        self.has_changes = true;
        self.needs_full = true;
    }

    /// Настройки проекта. Испорченный `config.json` не применяется, пока есть прежние годные.
    ///
    /// # Ошибки
    ///
    /// Файл негоден, а прежних настроек нет: это запуск.
    fn applied(&mut self) -> Result<Arc<Applied>, String> {
        let config = project_config(self.root.as_str());
        if let Some(applied) = &self.applied {
            if applied.config == config && config.is_some() {
                self.refused = None;
                return Ok(applied.clone());
            }
        }
        let mut problems = Vec::new();
        match ci_index::config::load(self.root.as_str(), &self.options, &mut problems) {
            Ok(settings) => {
                let applied = Arc::new(Applied {
                    config,
                    settings,
                    problems,
                });
                self.applied = Some(applied.clone());
                self.refused = None;
                Ok(applied)
            }
            Err(error) => {
                let Some(applied) = &self.applied else {
                    return Err(format!("Загрузка IndexConfig: {error}"));
                };
                let refused = Some(config.unwrap_or_default());
                if self.refused != refused {
                    self.refused = refused;
                    log::warn(format!(
                        "[{}] config.json не применён, действуют прежние настройки: {error}",
                        self.root
                    ));
                }
                Ok(applied.clone())
            }
        }
    }

    /// Текст `config.json`, который действует.
    pub fn project(&self) -> Option<&str> {
        match &self.applied {
            Some(applied) => applied.config.as_deref(),
            None => None,
        }
    }

    /// Читает индекс с диска или строит его. `true` — построен заново.
    pub fn start(&mut self) -> Result<bool, String> {
        self.applied()?;
        self.placed = placed(self.root.as_str());
        self.trusted = 0;
        let is_built = !self.load();
        self.look()?;
        if is_built {
            self.build()?;
        } else {
            self.refresh()?;
        }
        self.publish();
        Ok(is_built)
    }

    /// Строит индекс заново, даже если прежний годится.
    pub fn rebuild(&mut self) -> Result<(), String> {
        self.applied()?;
        self.placed = placed(self.root.as_str());
        self.known = Vec::new();
        self.look()?;
        self.build()?;
        self.publish();
        Ok(())
    }

    /// Есть ли индекс, который можно продолжить.
    fn load(&mut self) -> bool {
        let path = changes::index_file(self.root.as_str());
        if changes::stamp(path.as_str()).is_none() {
            return false;
        }
        let loaded = match changes::load(self.root.as_str()) {
            Ok(loaded) => match loaded.index.verify() {
                Ok(()) => Ok(loaded),
                Err(error) => Err(error),
            },
            Err(error) => Err(error),
        };
        match loaded {
            Ok(loaded) => {
                self.needs_full = false;
                self.version = loaded.version;
                self.has_changes = !loaded.index.is_whole();
                self.accept(loaded.index);
                self.is_unsaved = false;
                true
            }
            Err(error) => {
                log::warn(format!("[{}] {error}; строю индекс заново", self.root));
                false
            }
        }
    }

    fn accept(&mut self, index: Index) {
        self.known = index.files.clone();
        self.index = Some(Arc::new(index));
    }

    fn build(&mut self) -> Result<(), String> {
        // Построение обходит папку само.
        self.found = None;
        let config = project_config(self.root.as_str());
        let began = now();
        let (index, problems) = match self.build_on_disk() {
            Some(built) => built,
            None => {
                self.is_unsaved = true;
                self.needs_full = true;
                match ci_index::build_with_problems(self.root.as_str(), &self.options) {
                    Ok(built) => built,
                    Err(error) => return Err(error.to_string()),
                }
            }
        };
        self.config = config;
        self.trusted = began;
        self.report(problems);
        self.stats = RefreshStats {
            added: index.files.len(),
            ..RefreshStats::default()
        };
        if self.needs_full {
            self.version = Version::default();
            self.has_changes = true;
        } else if let Some(base) = index.base() {
            self.start_changes(&base, None);
        }
        self.accept(index);
        self.find_skipped();
        self.find_unread();
        Ok(())
    }

    /// `None` — писать нельзя или не вышло: индекс построится в памяти.
    fn build_on_disk(&mut self) -> Option<(Index, Vec<Problem>)> {
        if !self.may_write() {
            return None;
        }
        let path = changes::index_file(self.root.as_str());
        match ci_index::build_into(self.root.as_str(), &self.options, path.as_str()) {
            Ok(built) => {
                self.needs_full = false;
                self.is_unsaved = false;
                self.failed = None;
                Some(built)
            }
            Err(error) => {
                self.complain(format!("индекс не сохранён: {error}"));
                None
            }
        }
    }

    /// Поручена ли запись этому процессу и туда ли она попадёт.
    fn may_write(&self) -> bool {
        match &self.lock {
            Some(lock) => lock.is_in_place(),
            None => false,
        }
    }

    fn report(&mut self, problems: Vec<Problem>) {
        if self.problems == problems {
            return;
        }
        self.unreadable.clear();
        for problem in &problems {
            self.unreadable.insert(problem.path.clone());
            log::warn(format!(
                "[{}] не прочитан {}: {}",
                self.root, problem.path, problem.message
            ));
        }
        self.problems = problems;
    }

    /// Индекс для запросов. Выгруженный читается с диска, а если не вышло — строится.
    pub fn index(&mut self) -> Result<Arc<Index>, String> {
        if self.index.is_none() && !self.load() {
            self.build()?;
        }
        match &self.index {
            Some(index) => Ok(index.clone()),
            None => Err("индекс не прочитан".to_string()),
        }
    }

    /// Освобождает память, если всё уже на диске.
    pub fn rest(&mut self) {
        if self.is_writer() && !self.is_unsaved {
            self.index = None;
        }
    }

    pub fn is_loaded(&self) -> bool {
        self.index.is_some()
    }

    /// Сравнивает папку с индексом по размеру и времени. Индекс при этом не меняется, но если
    /// его папку удалили или заменили, право писать теряется.
    pub fn check(&mut self) -> Result<Pending, String> {
        self.check_place();
        let pending = self.look()?;
        if pending.is_empty() {
            if let Some(seen) = self.found.take() {
                self.trusted = seen.began;
            }
        }
        Ok(pending)
    }

    /// Сверка, после которой обход остаётся для `refresh`.
    fn look(&mut self) -> Result<Pending, String> {
        self.found = None;
        let applied = self.applied()?;
        let began = now();
        let mut found = match walk::walk(self.root.as_str(), &applied.settings) {
            Ok(found) => found,
            Err(error) => return Err(error.to_string()),
        };
        self.threads = found.threads;
        let mut pending = Pending {
            is_forced: self.is_damaged() || applied.config != self.config,
            is_extra: found.aside != self.aside || self.is_extra_stale(),
            ..Pending::default()
        };
        let seen_at = now();
        let mut unknown = Vec::new();
        let mut unread = BTreeSet::new();
        for place in &found.unreadable {
            unread.insert(place.path.clone());
        }
        let mut replaced = 0;
        let mut at = 0;
        for file in found.files.iter_mut() {
            while at < self.known.len() && self.known[at].path < file.path {
                self.note_missing(at, &found.unreadable, &mut pending);
                at += 1;
            }
            let (size, mtime) = (file.size as i64, file.mtime);
            if at < self.known.len() && self.known[at].path == file.path {
                let known = &self.known[at];
                let is_changed = if known.size != size || known.mtime != mtime {
                    self.is_readable(file, &mut unread)
                } else if mtime > seen_at {
                    // Время ещё не наступило, поэтому сомнение не пройдёт само. Ждать с
                    // записью индекса из-за него нельзя.
                    match hash_of(file) {
                        Some(hash) => hash != known.content_hash,
                        None => false,
                    }
                } else {
                    if self.is_replaced(file, known, seen_at) {
                        file.must_read = true;
                        replaced += 1;
                    } else if is_recent(known) {
                        pending.doubtful += 1;
                    }
                    false
                };
                if is_changed {
                    pending.files.push((file.path.clone(), size, mtime));
                }
                at += 1;
                continue;
            }
            let hash = if mtime > seen_at {
                hash_of(file).unwrap_or_default()
            } else {
                String::new()
            };
            let is_new = match self.skipped_at(file) {
                Some(skipped) if mtime > seen_at => skipped.hash != hash,
                Some(skipped) => {
                    let is_replaced = file.changed_at >= skipped.seen_at - LATE_SECONDS
                        && file.changed_at <= seen_at;
                    if is_replaced || mtime >= skipped.seen_at - RACY_SECONDS {
                        pending.doubtful += 1;
                    }
                    false
                }
                None => self.is_readable(file, &mut unread),
            };
            if is_new {
                pending.files.push((file.path.clone(), size, mtime));
            }
            unknown.push(Skipped {
                path: file.path.clone(),
                size: file.size,
                mtime,
                seen_at,
                hash,
            });
        }
        while at < self.known.len() {
            self.note_missing(at, &found.unreadable, &mut pending);
            at += 1;
        }
        // Файла, которого нет в индексе, убыль среди известных не выдаст, а данные 1С о нём есть:
        // например, об обычной форме, у которой не разобран модуль.
        for skipped in &self.skipped {
            let path = skipped.path.as_str();
            let is_left = unknown
                .binary_search_by(|file: &Skipped| file.path.as_str().cmp(path))
                .is_ok();
            if !is_left && !walk::is_under(path, &found.unreadable) {
                pending.is_extra = true;
            }
        }
        self.unread = unread;
        self.unknown = unknown;
        self.aside_seen = found.aside.clone();
        if self.trusted == 0 && replaced > MANY_FILES {
            // Папку скопировали или сменили ей права, пока за ней не следили. Перечитывать всё
            // из-за этого нельзя: как и у оригинала, хватает размера и времени.
            for file in found.files.iter_mut() {
                file.must_read = false;
            }
            replaced = 0;
        }
        pending.doubtful += replaced;
        self.found = Some(Seen {
            walk: found,
            applied,
            began,
        });
        Ok(pending)
    }

    /// Мог ли файл с прежними размером и временем смениться с прошлого чтения: у такого новее
    /// ctime. Права и ссылки меняют ctime тоже, поэтому последнее слово за содержимым.
    fn is_replaced(&self, file: &Found, known: &FileInfo, seen_at: i64) -> bool {
        let since = if self.trusted > 0 {
            self.trusted
        } else {
            ci_index::clock::parse(known.indexed_at.as_str()).unwrap_or(0)
        };
        // Время из будущего — сбитые часы: сомнение не прошло бы само.
        file.changed_at >= since - LATE_SECONDS && file.changed_at <= seen_at
    }

    /// Недоступное — не удалённое.
    fn note_missing(&self, at: usize, unreadable: &[Problem], pending: &mut Pending) {
        let path = &self.known[at].path;
        if !walk::is_under(path.as_str(), unreadable) {
            pending.files.push((path.clone(), -1, 0));
        }
    }

    /// Пора ли читать новый или изменённый файл. Тот, что не прочитался прошлый раз и не
    /// читается до сих пор, только называется.
    fn is_readable(&self, file: &Found, unread: &mut BTreeSet<String>) -> bool {
        if self.unreadable.contains(file.path.as_str()) && std::fs::read(&file.full).is_err() {
            unread.insert(file.path.clone());
            return false;
        }
        true
    }

    /// Файл, от которого индекс отказался, если с тех пор он не менялся.
    fn skipped_at(&self, file: &Found) -> Option<&Skipped> {
        let found = self
            .skipped
            .binary_search_by(|known| known.path.cmp(&file.path));
        match found {
            Ok(at)
                if self.skipped[at].size == file.size && self.skipped[at].mtime == file.mtime =>
            {
                Some(&self.skipped[at])
            }
            _ => None,
        }
    }

    /// Испорчен ли файл индекса: это видно, только когда дело доходит до плохой страницы.
    fn is_damaged(&self) -> bool {
        match &self.index {
            Some(index) => index.problem().is_some(),
            None => false,
        }
    }

    /// Перечитывает изменившиеся файлы и пишет файл изменений. Если изменений много или
    /// записать их не вышло, индекс остаётся новее диска: см. `publish`.
    pub fn refresh(&mut self) -> Result<RefreshStats, String> {
        if self.is_damaged() {
            log::warn(format!("[{}] индекс испорчен; строю заново", self.root));
            self.build()?;
            return Ok(self.stats.clone());
        }
        let index = self.index()?;
        if self.found.is_none() {
            self.look()?;
        }
        let Some(seen) = self.found.take() else {
            return Err("папка не просмотрена".to_string());
        };
        let applied = seen.applied;
        let mut found = ci_index::changes_with(&index, &applied.settings, seen.walk);
        let mut problems = applied.problems.clone();
        problems.append(&mut found.problems);
        let stats = found.stats.clone();
        let is_changed = !found.files.is_empty() || !found.removed.is_empty();
        let layer = index.changes(found.files, &found.removed);
        let mut index = (*index).clone();
        for (file, read_at) in &found.confirmed {
            // Прочитанному из-за одного ctime новое время не нужно: ответы не должны меняться.
            if is_recent(&index.files[*file]) {
                index.confirm(*file, read_at.as_str());
            }
        }
        self.config = applied.config.clone();
        self.trusted = seen.began;
        self.report(problems);
        if is_changed {
            let layered = match layer {
                Ok(layer) => self.with_layer(&index, &layer),
                Err(error) => Err(error),
            };
            match layered {
                Ok(layered) => index = layered,
                Err(error) => {
                    log::warn(format!("[{}] {error}; строю индекс заново", self.root));
                    self.build()?;
                    return Ok(self.stats.clone());
                }
            }
        }
        self.accept(index);
        self.find_skipped();
        self.find_unread();
        self.stats = stats.clone();
        Ok(stats)
    }

    /// Индекс с новыми изменениями: по возможности из файла, иначе в памяти.
    fn with_layer(&mut self, index: &Index, layer: &Changes) -> std::io::Result<Index> {
        self.has_changes = !layer.files.is_empty() || !layer.removed.is_empty();
        self.is_unsaved = true;
        let is_recent = match self.saved {
            Some(saved) => saved.elapsed() < SAVE_INTERVAL,
            None => false,
        };
        if !is_recent && has_many(layer, index.files.len()) {
            self.needs_full = true;
        }
        if let Some(segment) = self.write_layer(layer) {
            return Ok(index.with_changes(segment, &layer.removed));
        }
        Ok(index.with_changes(layer.build("")?, &layer.removed))
    }

    /// Пишет файл изменений. `None` — это не наше дело, нужна запись целиком или не вышло.
    fn write_layer(&mut self, layer: &Changes) -> Option<Arc<Segment>> {
        if self.needs_full || !self.may_write() {
            return None;
        }
        let base = self.version.index.clone();
        let written = changes::write(self.root.as_str(), base.as_str(), None, layer);
        self.placed = placed(self.root.as_str());
        match written {
            Ok(segment) => {
                self.version.changes = changes::print_of(&segment);
                self.is_unsaved = false;
                self.failed = None;
                Some(segment)
            }
            Err(error) => {
                self.complain(format!("изменения не сохранены: {error}"));
                None
            }
        }
    }

    /// Запоминает неудачную запись. Повторы той же неудачи журналу не нужны.
    fn complain(&mut self, trouble: String) {
        if self.failed.is_none() || self.trouble != trouble {
            log::error(format!("[{}] {trouble}", self.root));
        }
        self.trouble = trouble;
        self.failed = Some(Instant::now());
    }

    /// Файлы, которые сверка видела, а индекс не взял. Непрочитанные к ним не относятся:
    /// какие они, неизвестно. Обход повторять нельзя: файл,
    /// появившийся после обновления, тоже попал бы в этот список и никогда не был бы прочитан.
    fn find_skipped(&mut self) {
        self.aside = self.aside_seen.clone();
        let mut skipped = Vec::new();
        let mut at = 0;
        for file in std::mem::take(&mut self.unknown) {
            while at < self.known.len() && self.known[at].path < file.path {
                at += 1;
            }
            let is_known = at < self.known.len() && self.known[at].path == file.path;
            if !is_known && !self.unreadable.contains(file.path.as_str()) {
                skipped.push(file);
            }
        }
        self.skipped = skipped;
    }

    /// Что из непрочитанного при последнем чтении расходится с индексом. Файл, который закрыли, не
    /// меняя, индекс знает верно.
    fn find_unread(&mut self) {
        self.unread.clear();
        for problem in &self.problems {
            let path = problem.path.as_str();
            let place = format!("{}/{path}", self.root);
            let known = self
                .known
                .binary_search_by(|known| known.path.as_str().cmp(path));
            let is_same = match (known, std::fs::metadata(place.as_str())) {
                (Ok(at), Ok(data)) => {
                    let mtime = match data.modified() {
                        Ok(time) => ci_index::clock::seconds(time),
                        Err(_) => 0,
                    };
                    data.is_file()
                        && self.known[at].size == data.len() as i64
                        && self.known[at].mtime == mtime
                }
                // Файла уже нет, и это дело следующей сверки.
                (_, Err(error)) => error.kind() == ErrorKind::NotFound,
                (Err(_), Ok(_)) => false,
            };
            if !is_same && path != PROJECT_CONFIG {
                self.unread.insert(path.to_string());
            }
        }
    }

    /// Записывает индекс целиком, если изменений для отдельного файла слишком много.
    /// Неудача не мешает отвечать, и запись повторится со следующим изменением.
    pub fn publish(&mut self) {
        if self.lock.is_none() || !self.needs_full {
            return;
        }
        if let Some(index) = self.index.clone() {
            let _ = self.save(&index);
        }
    }

    /// Добивается, чтобы на диске было всё, что известно: его читают другие процессы.
    ///
    /// # Ошибки
    ///
    /// Записать не удалось. Индекс в памяти цел, и попытку можно повторить; слишком ранний повтор
    /// отвечает прежней ошибкой.
    pub fn store(&mut self) -> Result<(), String> {
        if self.lock.is_none() || !self.is_unsaved {
            return Ok(());
        }
        if self.is_retry_early(RETRY_TIME, RETRY_SHARE) {
            return Err(self.trouble.clone());
        }
        let index = self.index()?;
        if !self.is_unsaved {
            // Выгруженный индекс построен заново, а с ним и записан.
            return Ok(());
        }
        if !self.needs_full {
            // Места может хватить на изменения, хотя для всего индекса его ещё нет.
            if let Ok(layer) = index.changes(Vec::new(), &[]) {
                if let Some(segment) = self.write_layer(&layer) {
                    self.accept(index.with_changes(segment, &layer.removed));
                    return Ok(());
                }
            }
            return self.outcome();
        }
        let saved = self.save(&index);
        if saved.is_err() && self.may_write() && index.verify().is_err() {
            // Файл испортили на месте, а содержимое читалось из него же.
            log::warn(format!("[{}] индекс испорчен; строю заново", self.root));
            self.build()?;
            return self.outcome();
        }
        saved
    }

    /// Не слишком ли рано пробовать запись после неудачи.
    pub fn is_retry_early(&self, least: Duration, share: u32) -> bool {
        match self.failed {
            Some(failed) => failed.elapsed() < least.max(self.save_cost.saturating_mul(share)),
            None => false,
        }
    }

    /// Дошло ли до диска всё, что известно.
    fn outcome(&self) -> Result<(), String> {
        if self.lock.is_some() && self.is_unsaved {
            return Err(self.trouble.clone());
        }
        Ok(())
    }

    fn save(&mut self, index: &Index) -> Result<(), String> {
        if !self.may_write() {
            self.complain(NOT_HERE.to_string());
            return Err(self.trouble.clone());
        }
        let started = Instant::now();
        let path = changes::index_file(self.root.as_str());
        let saved = ci_index::save(index, path.as_str());
        self.saved = Some(Instant::now());
        self.save_cost = started.elapsed();
        self.placed = placed(self.root.as_str());
        let base = match saved {
            Ok(base) => base,
            Err(error) => {
                self.complain(format!("индекс не сохранён: {path}: {error}"));
                return Err(self.trouble.clone());
            }
        };
        // Читатель, у которого наложены все прежние изменения, узнает, что содержимое то же.
        let from = if self.is_unsaved || self.version.index.is_empty() {
            None
        } else {
            Some(self.version.clone())
        };
        self.start_changes(&base, from);
        self.failed = None;
        self.is_unsaved = false;
        self.needs_full = false;
        self.accept(Index::new(self.root.clone(), base, None, &[]));
        log::info(format!(
            "[{}] индекс сохранён: {}, {}",
            self.root,
            human::files(index.files.len()),
            human::millis(started.elapsed().as_millis())
        ));
        Ok(())
    }

    /// Рядом с новым индексом нужен новый файл изменений, пока пустой.
    fn start_changes(&mut self, base: &Segment, from: Option<Version>) {
        self.has_changes = false;
        self.version = Version {
            index: changes::print_of(base),
            changes: String::new(),
        };
        let print = self.version.index.clone();
        let empty = Changes::default();
        let written = changes::write(self.root.as_str(), print.as_str(), from, &empty);
        self.placed = placed(self.root.as_str());
        match written {
            Ok(segment) => self.version.changes = changes::print_of(&segment),
            Err(error) => log::warn(format!(
                "[{}] файл изменений не записан: {error}",
                self.root
            )),
        }
    }

    /// Есть ли смысл записать индекс целиком: изменения лежат отдельным файлом.
    pub fn has_changes_file(&self) -> bool {
        self.has_changes
    }

    /// Сколько заняла последняя запись индекса целиком; ноль - её ещё не было.
    pub fn save_cost(&self) -> Duration {
        self.save_cost
    }

    /// Сколько займёт следующая. Пока не измерено, считается по размеру: большому индексу незачем
    /// переписываться сразу после первой правки.
    pub fn next_save_cost(&self) -> Duration {
        if self.save_cost > Duration::ZERO {
            return self.save_cost;
        }
        match std::fs::metadata(changes::index_file(self.root.as_str())) {
            Ok(data) => Duration::from_millis(data.len() / SAVE_SPEED),
            Err(_) => Duration::ZERO,
        }
    }

    /// Во сколько раз дольше самой сверки работал процессор. Четыре потока обходят папку вдвое
    /// быстрее одного, поэтому потоков считается половина.
    pub fn check_load(&self) -> u32 {
        (self.threads / 2).clamp(1, 8) as u32
    }

    /// Записывает индекс целиком, если на диске лежит не он один.
    ///
    /// # Ошибки
    ///
    /// Записать не удалось; журнал об этом уже знает.
    pub fn flush(&mut self) -> Result<(), String> {
        if self.lock.is_none() || (!self.has_changes && !self.is_unsaved) {
            return Ok(());
        }
        if !self.may_write() {
            return Err(NOT_HERE.to_string());
        }
        let index = match self.index() {
            Ok(index) => index,
            Err(message) => {
                log::error(format!("[{}] {message}", self.root));
                return Err(message);
            }
        };
        self.save(&index)
    }

    /// Записывает всё и освобождает блокировку. Ошибки те же, что у `flush`.
    pub fn finish(mut self) -> Result<(), String> {
        let flushed = self.flush();
        self.release();
        flushed
    }

    /// Отдаёт право писать другому процессу. Индекс остаётся в памяти.
    pub fn release(&mut self) {
        if let Some(lock) = self.lock.take() {
            lock.release();
        }
    }
}
