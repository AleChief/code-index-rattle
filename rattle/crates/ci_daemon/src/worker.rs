//! Поток одной папки: строит индекс и держит его свежим.
//!
//! Уведомлений об изменениях файлов в std нет, поэтому папка сверяется с индексом по размеру
//! и времени файлов: время от времени и по просьбе `/path-status`.

use crate::budget::Budget;
use crate::changes::Placed;
use crate::extra::{self, Extra};
use crate::human;
use crate::ipc::PathStatus;
use crate::keeper::{Keeper, Pending};
use crate::languages;
use crate::lock::{self, Lock, LockError};
use crate::log;
use crate::server::Shared;
use crate::signal::{Signal, Wake};
use crate::targets::Targets;
use crate::unread::Unread;
use ci_base::index::Index;
use ci_config::daemon::{IndexerSection, PathEntry};
use ci_index::Options;
use ci_json::Json;
use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Повтор после ошибки и ожидание чужой блокировки.
const LOCK_PAUSE: Duration = Duration::from_secs(2);
const ERROR_PAUSE: Duration = Duration::from_secs(5);
/// Столько папка считается горячей после запроса или правки: см. `budget`.
const HOT_TIME: Duration = Duration::from_secs(600);
/// Первая сверка после построения: за это время файлы могли измениться.
const FIRST_PAUSE: Duration = Duration::from_secs(1);
/// Во сколько раз пауза перед повтором неудавшейся записи длиннее её самой.
const STORE_SHARE: u32 = 20;
/// Папку индекса удалили. Новая создаётся, когда столько времени больше ничего не пропадает:
/// возможно, удаляют весь репозиторий.
const CALM_PAUSE: Duration = Duration::from_secs(2);
/// Столько без изменений — и индекс записывается целиком.
const QUIET_TIME: Duration = Duration::from_secs(30);
/// И ещё во столько раз больше, чем занимает сама запись.
const QUIET_SHARE: u32 = 100;
/// Столько изменений применяются посреди другой работы.
const FEW_FILES: usize = 64;
/// Как часто проверяется, не готовы ли данные языка.
const EXTRA_POLL: Duration = Duration::from_millis(20);
/// Разбор глубоко вложенного кода идёт на стеке потока.
const EXTRA_STACK: usize = 32 * 1024 * 1024;

/// Ограничивает число папок, которые строятся одновременно.
pub struct Limiter {
    /// 0 — без ограничения.
    most: usize,
    busy: Mutex<usize>,
    freed: Condvar,
}

impl Limiter {
    pub fn new(most: usize) -> Limiter {
        Limiter {
            most,
            busy: Mutex::new(0),
            freed: Condvar::new(),
        }
    }

    /// Ждёт места. `false` — папку останавливают, и место не занято.
    fn enter(&self, signal: &Signal) -> bool {
        let mut busy = match self.busy.lock() {
            Ok(busy) => busy,
            Err(error) => error.into_inner(),
        };
        while self.most > 0 && *busy >= self.most {
            if signal.is_stopping() {
                return false;
            }
            // Остановка приходит не сюда, поэтому ожидание идёт короткими отрезками.
            busy = match self.freed.wait_timeout(busy, Duration::from_millis(200)) {
                Ok((busy, _)) => busy,
                Err(error) => error.into_inner().0,
            };
        }
        if signal.is_stopping() {
            return false;
        }
        *busy += 1;
        true
    }

    fn leave(&self) {
        let mut busy = match self.busy.lock() {
            Ok(busy) => busy,
            Err(error) => error.into_inner(),
        };
        *busy = busy.saturating_sub(1);
        self.freed.notify_all();
    }
}

/// Что нужно потоку папки.
pub struct Job {
    /// Путь после разрешения ссылок.
    pub root: String,
    pub entry: PathEntry,
    pub indexer: IndexerSection,
    pub shared: Arc<Shared>,
    pub signal: Arc<Signal>,
    pub limiter: Arc<Limiter>,
    pub budget: Arc<Budget>,
    pub targets: Arc<Targets>,
}

/// Сроки сбора пачки изменений.
struct Pace {
    /// Тишина, после которой пачка считается законченной.
    debounce: Duration,
    /// Дольше этого пачка не собирается.
    batch: Duration,
    /// Правка одного файла обрабатывается сразу.
    is_quick: bool,
}

/// Настройка папки в `daemon.toml`, затем в `config.json` проекта, затем по умолчанию.
fn setting(project: &Option<Json>, given: Option<u64>, name: &str, default: u64) -> u64 {
    if let Some(value) = given {
        return value;
    }
    let Some(json) = project else {
        return default;
    };
    match json.get(name).and_then(Json::as_i64) {
        Some(value) => u64::try_from(value).unwrap_or(default),
        None => default,
    }
}

fn pace(entry: &PathEntry, project: &Option<Json>) -> Pace {
    Pace {
        debounce: Duration::from_millis(setting(project, entry.debounce_ms, "debounce_ms", 1500)),
        batch: Duration::from_millis(setting(project, entry.batch_ms, "batch_ms", 30_000)),
        is_quick: setting(project, entry.quick_window_ms, "quick_window_ms", 50) > 0,
    }
}

/// Почему поток перестал следить за папкой.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    /// Демон останавливают или папку убрали из настроек.
    Stop,
    /// Папку индекса удалили или подменили: начинать надо сначала.
    Displaced,
}

/// Работает до остановки. Ошибка папки видна в её состоянии, и работа повторяется.
pub fn run(job: Job) {
    let root = job.root.as_str();
    let options = Options {
        max_code_file_size: job.entry.max_code_file_size(&job.indexer) as u64,
        ..ci_index::default_options()
    };
    loop {
        let Some(lock) = wait_for_lock(&job) else {
            break;
        };
        let mut worker = Worker {
            keeper: Keeper::new(root, options.clone(), Some(lock)),
            language: languages::language_of(&job.entry.language, root),
            extra: None,
            placed: Placed::default(),
            trouble: String::new(),
            needs_extra: false,
            is_built: None,
            owed: BTreeMap::new(),
            owes_all: false,
            tried: Instant::now(),
            quiet: Instant::now(),
            edited: None,
            renewals: 0,
            is_left: false,
            is_final: false,
            unread: Unread::default(),
            job: &job,
        };
        let end = match worker.start() {
            Some(end) => end,
            None => worker.watch(),
        };
        if end == End::Stop {
            // О неудачной записи журнал уже знает.
            let _ = worker.keeper.finish();
            break;
        }
        if !worker.wait_calm() {
            break;
        }
    }
    job.budget.forget(root);
    log::info(format!("[{root}] слежение остановлено"));
}

fn wait_for_lock(job: &Job) -> Option<Lock> {
    let root = job.root.as_str();
    let mut told = String::new();
    loop {
        if job.signal.is_stopping() {
            return None;
        }
        let (reason, pause) = if let Err(error) = std::fs::read_dir(root) {
            (
                format!(
                    "Не удалось разрешить путь: папки {root} нет или она недоступна ({error}). \
                     Проверьте path в daemon.toml"
                ),
                ERROR_PAUSE,
            )
        } else {
            match lock::acquire_index(root) {
                Ok(lock) => {
                    if !told.is_empty() {
                        log::info(format!("[{root}] папка освободилась, работа продолжается"));
                        // Дальше может быть очередь на построение, а причины ошибки уже нет.
                        job.shared.state.set_status(root, PathStatus::NotStarted);
                    }
                    return Some(lock);
                }
                Err(LockError::Failed(message)) => {
                    (format!("Блокировка базы: {message}"), ERROR_PAUSE)
                }
                Err(busy) => (
                    format!("база занята другим писателем, ожидание: {busy}"),
                    LOCK_PAUSE,
                ),
            }
        };
        if told != reason {
            log::warn(format!("[{root}] {reason}"));
            if !job.signal.is_stopping() {
                job.shared.state.set_error(root, reason.as_str());
            }
            told = reason;
        }
        if job.signal.pause(pause) {
            return None;
        }
    }
}

struct Worker<'a> {
    keeper: Keeper,
    language: Option<String>,
    extra: Option<Extra>,
    /// Файлы данных языка сразу после записи.
    placed: Placed,
    /// Почему данные языка не записались; пусто — записаны.
    trouble: String,
    /// Индекс обновлён, а данные языка — нет: прошлый раз не вышло.
    needs_extra: bool,
    /// Построен ли индекс при запуске заново; `None` — запуск ещё не удался.
    is_built: Option<bool>,
    /// Изменённые файлы, о новых ответах на которые кэшам ещё не сказано.
    owed: BTreeMap<String, i64>,
    /// То же обо всей папке: сменились её настройки.
    owes_all: bool,
    /// Когда данные языка записывались последний раз.
    tried: Instant,
    /// С каких пор папка не меняется: с последней правки или с запуска.
    quiet: Instant,
    /// Когда замечена последняя правка. Запуск — не правка.
    edited: Option<Instant>,
    /// Сколько раз обновлялся индекс.
    renewals: u64,
    /// Сверка посреди другой работы нашла то, что сама не применила: «готово» было бы неправдой.
    is_left: bool,
    /// Данные языка считаются в последний раз: индекс под ними не меняется.
    is_final: bool,
    unread: Unread,
    job: &'a Job,
}

impl<'a> Worker<'a> {
    fn root(&self) -> &str {
        self.job.root.as_str()
    }

    /// Если папку убрали и добавили снова, состояние принадлежит уже новому потоку.
    fn set(&self, status: PathStatus) {
        if !self.job.signal.is_stopping() {
            self.job.shared.state.set_status(self.root(), status);
        }
    }

    /// Каким бы путём ни закончилась удачная сверка, папка готова.
    fn show_ready(&self) {
        if !self.job.shared.state.is_ready(self.root()) {
            self.set(PathStatus::Ready);
        }
    }

    /// Первое построение или сверка при запуске. `None` — удалось, пора следить.
    fn start(&mut self) -> Option<End> {
        log::info(format!("[{}] ожидание очереди на индексацию", self.root()));
        loop {
            if !self.job.limiter.enter(&self.job.signal) {
                return Some(End::Stop);
            }
            self.set(PathStatus::InitialIndexing);
            self.job.shared.state.set_progress(self.root(), 0, 0);
            let outcome = self.start_once();
            self.job.limiter.leave();
            match outcome {
                Ok(()) => {
                    match self.all_read() {
                        Ok(()) => self.set(PathStatus::Ready),
                        Err(message) => self.fail(message.as_str()),
                    }
                    return None;
                }
                Err(message) => self.fail(message.as_str()),
            }
            if self.job.signal.rest(self.retry_pause()) {
                return Some(End::Stop);
            }
            if self.keeper.is_displaced() {
                return Some(End::Displaced);
            }
        }
    }

    /// Неудачная запись большого индекса занимает диск надолго, поэтому повторяется реже.
    fn retry_pause(&self) -> Duration {
        let cost = self.keeper.save_cost().saturating_mul(STORE_SHARE);
        ERROR_PAUSE.max(cost)
    }

    fn start_once(&mut self) -> Result<(), String> {
        let started = Instant::now();
        // Построенное, но не записанное, второй раз строить незачем.
        let is_built = match self.is_built {
            Some(is_built) => is_built,
            None => self.keeper.start()?,
        };
        self.is_built = Some(is_built);
        self.keeper.store()?;
        let index = self.keeper.index()?;
        log::info(format!(
            "[{}] {}: {} за {}, память демона {}",
            self.root(),
            if is_built {
                "индекс построен"
            } else {
                "индекс сверен с диском"
            },
            human::files(index.files.len()),
            human::millis(started.elapsed().as_millis()),
            human::memory()
        ));
        self.open_extra()
    }

    /// Данные языка читаются с диска или строятся, и тогда сохраняются.
    fn open_extra(&mut self) -> Result<(), String> {
        let index = self.keeper.index()?;
        let extra = Extra::open(&index, self.root(), self.language.as_deref())?;
        self.keep_extra(extra, &index);
        self.needs_extra = false;
        // Построение занимает сотни мегабайт, а дальше демону нужны единицы.
        drop(index);
        ci_memory::release();
        Ok(())
    }

    /// Записывает данные языка. Неудача на ответы не влияет: сервер видит, что файл не от этого
    /// индекса, и считает их сам. Но это долго, поэтому запись повторяется.
    fn keep_extra(&mut self, mut extra: Extra, index: &Index) {
        if !self.keeper.is_displaced() {
            let saved = extra.save(index);
            self.tried = Instant::now();
            self.placed = extra::placed(self.root());
            let trouble = match saved {
                Ok(()) => String::new(),
                Err(error) => format!("данные языка не сохранены: {error}"),
            };
            if !trouble.is_empty() && self.trouble != trouble {
                log::warn(format!("[{}] {trouble}", self.root()));
            }
            self.trouble = trouble;
        }
        self.keeper.watch_extra(&extra, index);
        self.extra = Some(extra);
    }

    /// Целы ли файлы данных языка; если нет, пишет их заново.
    fn check_extra(&mut self) -> Result<(), String> {
        if self.needs_extra {
            return self.open_extra();
        }
        if !self.trouble.is_empty() {
            if self.tried.elapsed() < ERROR_PAUSE {
                return Ok(());
            }
            if let Some(extra) = self.extra.take() {
                let index = self.keeper.index()?;
                self.keep_extra(extra, &index);
                return Ok(());
            }
        }
        if extra::placed(self.root()) != self.placed {
            log::warn(format!(
                "[{}] файлы с данными языка удалили или изменили; записываю их заново",
                self.root()
            ));
            return self.open_extra();
        }
        Ok(())
    }

    fn fail(&self, message: &str) {
        log::error(format!("[{}] {message}", self.root()));
        self.show_error(message);
    }

    fn show_error(&self, message: &str) {
        if !self.job.signal.is_stopping() {
            self.job.shared.state.set_error(self.root(), message);
        }
    }

    /// Когда начать следующую сверку, если о ней не попросят. `is_failing` — папка не готова:
    /// причина может уйти в любую минуту.
    fn interval(&self, cost: Duration, is_failing: bool) -> Duration {
        let is_asked = match self.job.signal.since_asked() {
            Some(time) => time < HOT_TIME,
            None => false,
        };
        let is_edited = match self.edited {
            Some(edited) => edited.elapsed() < HOT_TIME,
            None => false,
        };
        // Кэш отвечает, не спрашивая демона: о правке он узнаёт только отсюда.
        let is_cached = !self.job.targets.urls().is_empty();
        let is_hot = is_asked || is_edited || is_cached || is_failing;
        let cost = cost.saturating_mul(self.keeper.check_load());
        self.job.budget.interval(self.root(), is_hot, cost)
    }

    fn watch(&mut self) -> End {
        self.job.signal.begin_watch();
        let mut pause = FIRST_PAUSE;
        let mut failure = String::new();
        loop {
            let is_asked = match self.job.signal.wait(pause) {
                Wake::Stop => return End::Stop,
                Wake::Asked => true,
                Wake::Timeout => false,
            };
            let (checked, cost) = self.check();
            if self.keeper.is_displaced() {
                return End::Displaced;
            }
            let outcome = match checked {
                Ok(pending) if pending.is_empty() => self.settle(),
                Ok(pending) => self.update(pending, is_asked, cost),
                Err(message) => Err(message),
            };
            pause = self.interval(cost, outcome.is_err());
            if self.is_left && outcome.is_ok() {
                // Кто ждал, получил ответ, а оставшееся применит сразу следующая сверка.
                self.is_left = false;
                pause = Duration::ZERO;
                continue;
            }
            self.is_left = false;
            match outcome {
                Ok(()) => {
                    if !failure.is_empty() {
                        log::info(format!("[{}] папка снова доступна", self.root()));
                        failure = String::new();
                    }
                    self.show_ready();
                }
                Err(message) => {
                    pause = pause.max(self.retry_pause());
                    if failure == message {
                        self.show_error(message.as_str());
                    } else {
                        self.fail(message.as_str());
                        failure = message;
                    }
                }
            }
            self.job.signal.end_check(cost);
        }
    }

    /// Сверка с диском и сколько она заняла.
    fn check(&mut self) -> (Result<Pending, String>, Duration) {
        self.job.signal.begin_check();
        let marks = self.job.signal.marks().again();
        let started = Instant::now();
        let checked = self.keeper.check();
        let cost = started.elapsed();
        if let Ok(pending) = &checked {
            if pending.files.is_empty() {
                self.job.signal.set_marks(marks);
            }
        }
        (checked, cost)
    }

    /// Папки индекса больше нет. Пока вокруг ещё что-то пропадает, новую создавать рано.
    /// `false` — слежение останавливают.
    fn wait_calm(&mut self) -> bool {
        self.set(PathStatus::InitialIndexing);
        self.job.signal.release_waiters();
        let mut last = None;
        while let Ok(pending) = self.keeper.check() {
            let mut gone = 0;
            for (_, size, _) in &pending.files {
                gone += usize::from(*size < 0);
            }
            // Правки не считаются: пока над папкой работают, они могут идти без перерыва.
            if last == Some(gone) {
                break;
            }
            last = Some(gone);
            if self.job.signal.pause(CALM_PAUSE) {
                return false;
            }
        }
        !self.job.signal.is_stopping()
    }

    /// Изменений нет: пора доделать то, что не вышло раньше, записать индекс целиком и
    /// освободить память.
    fn settle(&mut self) -> Result<(), String> {
        self.keeper.store()?;
        self.check_extra()?;
        self.tell_targets();
        let quiet = self.quiet.elapsed();
        // Запись большого индекса не должна следовать за каждой мелкой правкой.
        let least = self.keeper.next_save_cost().saturating_mul(QUIET_SHARE);
        if quiet >= QUIET_TIME
            && quiet >= least
            && self.keeper.has_changes_file()
            && !self.keeper.is_retry_early(QUIET_TIME, QUIET_SHARE)
        {
            // Неудача ничего не портит: на диске остаются прежний индекс и изменения к нему.
            let _ = self.keeper.flush();
        }
        if quiet >= HOT_TIME && self.keeper.is_loaded() && self.trouble.is_empty() {
            self.keeper.rest();
            self.extra = None;
        }
        self.all_read()
    }

    /// `config.json` проекта, который действует.
    fn project(&self) -> Option<Json> {
        let text = self.keeper.project()?;
        Json::parse(text.strip_prefix('\u{feff}').unwrap_or(text)).ok()
    }

    /// Ждёт, пока папка перестанет меняться: переключение ветки лучше прочитать один раз. Но только
    /// пока никто не спрашивает: ответ по прежнему индексу ничем не отличался бы от верного.
    /// `None` - слежение останавливают.
    fn collect(&mut self, mut pending: Pending, is_asked: bool) -> Result<Option<Pending>, String> {
        let pace = pace(&self.job.entry, &self.project());
        let is_urgent = pending.is_forced || is_asked;
        if is_urgent || (pending.files.len() <= 1 && pace.is_quick) {
            return Ok(Some(pending));
        }
        let started = Instant::now();
        loop {
            let left = pace.batch.saturating_sub(started.elapsed());
            if left.is_zero() {
                return Ok(Some(pending));
            }
            let wake = self.job.signal.wait(left.min(pace.debounce));
            if wake == Wake::Stop {
                return Ok(None);
            }
            // Ждущих отпустит начало работы, а если менять уже нечего - конец сверки.
            let next = self.check().0?;
            if wake == Wake::Asked || next == pending {
                return Ok(Some(next));
            }
            pending = next;
        }
    }

    /// `cost` - сколько заняла сверка, которая нашла `pending`.
    fn update(&mut self, pending: Pending, is_asked: bool, cost: Duration) -> Result<(), String> {
        let Some(pending) = self.collect(pending, is_asked)? else {
            return Ok(());
        };
        if pending.is_empty() {
            return Ok(());
        }
        let count = pending.files.len();
        let is_visible = count > 0 || pending.is_forced || pending.is_extra;
        if is_visible {
            self.set(PathStatus::ReindexingBatch);
            self.job.shared.state.set_progress(self.root(), 0, count);
            if count > FEW_FILES || pending.is_forced {
                self.job.signal.release_waiters();
            } else {
                // Мелкая правка применяется быстро: кто ждёт, дождётся готового ответа.
                self.job.signal.note_edit();
            }
        }
        let is_changed = self.renew_index(&pending)?;
        // Общим инструментам данные языка не нужны, а индекс - сразу.
        let _ = self.keeper.store();
        let is_settled = match &self.extra {
            Some(extra) => extra.is_settled(),
            None => true,
        };
        if is_changed || pending.is_extra || !is_settled || self.needs_extra {
            self.note_edit();
            self.needs_extra = true;
            self.update_extra(cost)?;
            self.needs_extra = false;
        }
        // Незаписанного сервер не видит: «готово» значило бы ответы по прежнему индексу.
        self.keeper.store()?;
        let outcome = self.all_read();
        if is_visible || is_changed || self.is_left {
            if outcome.is_ok() {
                self.set(PathStatus::Ready);
                if self.is_left {
                    self.job.signal.resume();
                } else {
                    self.job.signal.end_check(cost);
                }
            }
            self.tell_targets();
        }
        outcome
    }

    /// Читает изменённое. `true` - индекс стал другим.
    fn renew_index(&mut self, pending: &Pending) -> Result<bool, String> {
        let is_visible = !pending.files.is_empty() || pending.is_forced || pending.is_extra;
        if !self.job.targets.urls().is_empty() {
            // От чего зависят данные языка, кэш не знает.
            self.owes_all |= pending.is_forced || pending.is_extra;
            for (path, _, mtime) in &pending.files {
                self.owed.insert(path.clone(), *mtime);
            }
        }
        if is_visible {
            let alias = self.job.entry.effective_alias();
            self.job
                .targets
                .mark_dirty(alias.as_str(), pending.present().as_slice());
        }
        let marks = self.job.signal.marks().with(self.root(), pending);
        self.job.signal.set_marks(marks);
        let started = Instant::now();
        let stats = self.keeper.refresh()?;
        let is_changed = stats.added + stats.changed + stats.removed > 0;
        if is_changed {
            self.renewals += 1;
            self.note_edit();
            log::info(format!(
                "[{}] индекс обновлён за {}: добавлено {}, изменено {}, удалено {}",
                self.root(),
                human::millis(started.elapsed().as_millis()),
                stats.added,
                stats.changed,
                stats.removed
            ));
        }
        Ok(is_changed)
    }

    /// Новые ответы уже можно получить: кэши должны забыть прежние.
    fn tell_targets(&mut self) {
        if self.owed.is_empty() && !self.owes_all {
            return;
        }
        let owed = std::mem::take(&mut self.owed);
        let files: Vec<(String, i64)> = owed.into_iter().collect();
        let is_whole = self.owes_all || self.has_trigrams();
        self.owes_all = false;
        self.job.targets.invalidate(
            self.job.entry.effective_alias().as_str(),
            files.as_slice(),
            is_whole,
        );
    }

    /// С триграммами `grep_code` отвечает без списка файлов, и кэш должен забыть всю папку.
    fn has_trigrams(&self) -> bool {
        match self.project() {
            Some(json) => json.get("grep_code_trigram").and_then(Json::as_bool) == Some(true),
            None => false,
        }
    }

    fn note_edit(&mut self) {
        self.quiet = Instant::now();
        self.edited = Some(self.quiet);
    }

    /// Пока правка не прочитана, в индексе прежняя версия файла, и «готово» было бы неправдой.
    /// Но ждать закрытый файл вечно нельзя: остальная папка нужна для ответов.
    fn all_read(&mut self) -> Result<(), String> {
        let released = self
            .unread
            .update(self.keeper.unread().iter(), Instant::now());
        for path in released {
            log::warn(format!(
                "[{}] файл {path} так и не прочитан: занят другим процессом или закрыт правами. \
                 В индексе осталась прежняя версия, папка отвечает без него, попытки продолжаются",
                self.root()
            ));
        }
        if !self.job.signal.is_stopping() {
            let list = self.unread.list();
            self.job.shared.state.set_unread(self.root(), list);
        }
        let waiting = self.unread.waiting();
        if waiting == 0 {
            return Ok(());
        }
        Err(format!(
            "не прочитано файлов: {waiting} — заняты другим процессом или закрыты правами, в \
             индексе их прежняя версия. Идут повторы; через две-три минуты папка ответит и без \
             этих файлов, их список — в get_stats, поле unread_files"
        ))
    }

    /// Приводит данные языка к индексу. Пока они считаются, папка меняется дальше и индекс
    /// обновляется, поэтому считать, возможно, придётся ещё раз. Во второй раз индекс уже не
    /// меняется: иначе при правках без перерыва папка никогда не стала бы готова.
    fn update_extra(&mut self, cost: Duration) -> Result<(), String> {
        self.is_final = false;
        loop {
            let renewals = self.renewals;
            self.count_extra(cost)?;
            self.is_final = true;
            let is_done = self.renewals == renewals;
            if is_done || self.job.signal.is_stopping() {
                return Ok(());
            }
        }
    }

    fn count_extra(&mut self, cost: Duration) -> Result<(), String> {
        let index = self.keeper.index()?;
        let Some(extra) = self.extra.take() else {
            // Данные выгружены из памяти вместе с индексом.
            return self.open_extra();
        };
        let language = self.language.clone();
        let language = language.as_deref();
        if !extra.is_used() && !Extra::applies(&index, language) {
            self.extra = Some(extra);
            return Ok(());
        }
        self.set(PathStatus::ReindexingExtras);
        // Индекс уже новый: тем, кто ждал сверки, есть что читать.
        self.job.signal.end_check(cost);
        let counted = self.beside(|| extra.refreshed(&index, language));
        match counted {
            Some(Ok(Some(extra))) => {
                self.keep_extra(extra, &index);
                drop(index);
                ci_memory::release();
            }
            Some(Ok(None)) => {
                self.keeper.confirm_extra(&extra, &index);
                self.extra = Some(extra);
            }
            Some(Err(error)) => {
                self.extra = Some(extra);
                return Err(error);
            }
            None => {
                self.extra = Some(extra);
                return Err("поток с данными языка остановился".to_string());
            }
        }
        Ok(())
    }

    /// Выполняет долгую `work` в отдельном потоке, а этот тем временем сверяет папку с диском по
    /// просьбам: на большой конфигурации 1С данные языка считаются секунды, и правка, сделанная за
    /// это время, иначе не попала бы в ответы. `None` - поток не закончил работу.
    fn beside<T: Send>(&mut self, work: impl Fn() -> T + Sync) -> Option<T> {
        std::thread::scope(|scope| {
            let builder = std::thread::Builder::new()
                .name("extra".to_string())
                .stack_size(EXTRA_STACK);
            let Ok(thread) = builder.spawn_scoped(scope, || work()) else {
                return Some(work());
            };
            while !thread.is_finished() {
                match self.job.signal.wait(EXTRA_POLL) {
                    Wake::Asked => self.glance(),
                    Wake::Timeout => {}
                    // Поток не прервать, остаётся дождаться.
                    Wake::Stop => std::thread::sleep(EXTRA_POLL),
                }
            }
            thread.join().ok()
        })
    }

    /// Сверка посреди другой работы. Мелкие правки сразу попадают в индекс. Остальное ждёт
    /// обычной сверки, а папка до неё не готова и тем, кому хватало индекса.
    fn glance(&mut self) {
        let (checked, cost) = self.check();
        let is_applied = match checked {
            Ok(pending) if pending.is_empty() => true,
            Ok(pending)
                if pending.files.len() <= FEW_FILES && !pending.is_forced && !self.is_final =>
            {
                let is_applied = self.renew_index(&pending).is_ok() && self.keeper.store().is_ok();
                if pending.is_extra {
                    // Данные языка считаются без этой перемены, а сверка её больше не назовёт.
                    self.renewals += 1;
                }
                is_applied
            }
            _ => false,
        };
        if is_applied {
            self.job.signal.end_check(cost);
        } else {
            self.is_left = true;
            self.set(PathStatus::ReindexingBatch);
            self.job.signal.release_waiters();
        }
    }
}
