//! Репозиторий сервера: свежий индекс к каждому вызову.
//!
//! Если папку ведёт демон, индекс пишет он (Р19), а сервер только читает его файлы. Если
//! демона нет или папки нет в его настройках, сервер сам держит индекс свежим, как это
//! делал бы демон, и отдаёт папку, когда демон появится.
//!
//! У каждого репозитория свой поток. Вызов просит у него проход — «сверь и дай индекс» — и
//! ждёт его с пределом; просьбы, пришедшие вместе, выполняет один проход.

use crate::fields::field;
use crate::settings::Place;
use ci_base::index::Index;
use ci_config::home;
use ci_config::repos::GitSettings;
use ci_daemon::changes;
use ci_daemon::client::{DaemonClient, Trouble, runtime_info};
use ci_daemon::extra::{self, Extra};
use ci_daemon::follower::{Follower, is_behind};
use ci_daemon::ipc::{PathInfo, PathStatus, Progress, RuntimeInfo, UnreadFiles};
use ci_daemon::keeper::Keeper;
use ci_daemon::lock::{self, LockError};
use ci_daemon::marks::Marks;
use ci_daemon::{human, languages, log, unread};
use ci_index::Options;
use ci_json::Json;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Сколько вызов ждёт прохода: первое построение большой папки длится минуты.
const PATIENCE: Duration = Duration::from_secs(30);
/// Шаг, с которым вызов переспрашивает демона, пока тот применяет изменения.
const POLL: Duration = Duration::from_millis(25);
/// Как часто поток папки просыпается без просьб: отдать папку появившемуся демону.
const TICK: Duration = Duration::from_secs(2);
/// Папка сверяется с диском не чаще этого и так, чтобы сверка занимала малую долю времени.
const CHECK_INTERVAL: Duration = Duration::from_millis(100);
const CHECK_SHARE: u32 = 5;
/// Столько без вызовов — и индекс уходит из памяти: на диске он есть.
const IDLE_TIME: Duration = Duration::from_secs(600);
/// Столько без правок — и индекс записывается целиком.
const QUIET_TIME: Duration = Duration::from_secs(30);
const QUIET_SHARE: u32 = 100;
/// Сколько помнить, что процесс из `daemon.json` не отвечает.
const ABSENT_TIME: Duration = Duration::from_secs(2);
/// Сколько свой индекс стоит на месте, пока демон догоняет его: дольше — одна сверка с диском
/// и новое ожидание.
const CATCH_UP_TIME: Duration = Duration::from_secs(2);
const STACK: usize = 32 * 1024 * 1024;

/// Чего ждёт инструмент.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    /// Хватает самого индекса.
    Text,
    /// Нужны и данные языка: граф вызовов, метаданные 1С.
    Full,
}

/// Индекс и данные языка к нему.
#[derive(Clone)]
pub struct Snapshot {
    pub index: Arc<Index>,
    pub extra: Arc<Extra>,
}

/// Состояние папки после прохода.
#[derive(Debug, Clone, PartialEq)]
enum Phase {
    /// Проходов ещё не было.
    Opening,
    Ready,
    /// Индекс новый, данные языка ещё прежние.
    Extras(Progress),
    Batch(Progress),
    Building(Progress),
    NotStarted(String),
    /// Папку убрали из настроек демона, ждать нечего.
    Closed(String),
    Failed(String),
}

/// Настройки, которые меняются без перезапуска.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Live {
    pub language: Option<String>,
    pub git: GitSettings,
    /// Порт из `serve.toml`. Своему репозиторию он не нужен, но его правка — тоже правка:
    /// после неё оригинал забывает, что уже отдано сессиям.
    pub port: u16,
}

struct Board {
    /// Номер последней просьбы и просьбы, на которую уже отвечено.
    asked: u64,
    done: u64,
    /// Когда пришёл последний из вызовов, которым ещё не ответили.
    since: Option<Instant>,
    phase: Phase,
    snapshot: Option<Snapshot>,
    live: Live,
    /// Что не читается, пока папку ведёт сам сервер.
    unread: Option<UnreadFiles>,
    called: Instant,
    is_stopping: bool,
}

pub struct Repo {
    pub alias: String,
    /// Полный путь после разрешения ссылок.
    pub root: String,
    options: Options,
    watch: Arc<Watch>,
    board: Mutex<Board>,
    changed: Condvar,
}

/// Спрашивает демона о папках.
pub struct Watch {
    client: DaemonClient,
    /// Процесс из `daemon.json`, который не ответил, и его отказ: о нём не спрашивают снова,
    /// пока не выйдет срок или файл не сменится.
    absent: Mutex<Option<(RuntimeInfo, Instant, Trouble)>>,
}

impl Default for Watch {
    fn default() -> Watch {
        Watch::new()
    }
}

impl Watch {
    pub fn new() -> Watch {
        Watch {
            client: DaemonClient::new(),
            absent: Mutex::new(None),
        }
    }

    pub fn client(&self) -> &DaemonClient {
        &self.client
    }

    pub fn status(&self, root: &str, waited: Duration) -> Result<PathInfo, Trouble> {
        let info = runtime_info();
        if let Some((known, since, trouble)) = &*lock_of(&self.absent) {
            if since.elapsed() < ABSENT_TIME && info.as_ref() == Some(known) {
                return Err(trouble.clone());
            }
        }
        let answer = self.client.path_status(root, waited);
        let absent = match (&answer, info) {
            (Err(Trouble::Offline(message)), Some(info)) => {
                Some((info, Instant::now(), Trouble::Offline(message.clone())))
            }
            _ => None,
        };
        *lock_of(&self.absent) = absent;
        answer
    }
}

fn lock_of<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(error) => error.into_inner(),
    }
}

/// Есть ли папка в настройках демона. Причину он называет только для незнакомых.
fn is_tracked(info: &PathInfo) -> bool {
    info.status != PathStatus::NotStarted || info.error.is_none()
}

fn phase_of(info: &PathInfo, root: &str) -> Phase {
    let progress = info.progress.unwrap_or_default();
    match info.status {
        PathStatus::Ready => Phase::Ready,
        PathStatus::ReindexingExtras => Phase::Extras(progress),
        PathStatus::ReindexingBatch => Phase::Batch(progress),
        PathStatus::InitialIndexing => Phase::Building(progress),
        PathStatus::NotStarted => Phase::NotStarted(format!(
            "Путь {root} есть в конфигурации демона и ждёт очереди на обход: после запуска \
             демон проверяет папки по нескольку за раз. Менять daemon.toml не нужно, повторите \
             запрос позже. Ход обхода показывает health."
        )),
        PathStatus::Error => Phase::Failed(match &info.error {
            Some(message) => message.clone(),
            None => "Неизвестная ошибка индексации".to_string(),
        }),
    }
}

fn unavailable(status: &str, progress: Option<Progress>, message: &str) -> Json {
    let mut fields = vec![field("status", Json::text(status))];
    if let Some(progress) = progress {
        fields.push(field("progress", progress.to_json()));
    }
    fields.push(field("message", Json::text(message)));
    Json::Object(fields)
}

/// Код состояния для `ci_proved::may_answer`.
fn phase_code(phase: &Phase) -> u8 {
    match phase {
        Phase::Ready => 0,
        Phase::Extras(_) => 1,
        Phase::Batch(_) => 2,
        Phase::Opening => 3,
        Phase::Building(_) => 4,
        Phase::NotStarted(_) | Phase::Closed(_) => 5,
        Phase::Failed(_) => 6,
    }
}

/// Ответ вместо данных, как у оригинала; `None` — инструменту хватает того, что есть. Решает
/// доказанная `ci_proved::may_answer`: по неготовому индексу инструмент не отвечает, и
/// «не найдено» бывает только у готового.
fn refusal(phase: &Phase, step: Step) -> Option<Json> {
    let step_code = match step {
        Step::Text => 0,
        Step::Full => 1,
    };
    if ci_proved::may_answer(phase_code(phase), step_code) {
        return None;
    }
    Some(match phase {
        Phase::Ready => return None,
        Phase::Extras(_) if step == Step::Text => return None,
        Phase::Extras(progress) => unavailable(
            "indexing",
            Some(*progress),
            "Досчитываются граф вызовов и метаданные после правки — повторите запрос",
        ),
        Phase::Batch(progress) => {
            unavailable("indexing", Some(*progress), "Применяется батч изменений")
        }
        Phase::Opening => first_build(Progress::default()),
        Phase::Building(progress) => first_build(*progress),
        Phase::NotStarted(message) | Phase::Closed(message) => {
            unavailable("not_started", None, message.as_str())
        }
        Phase::Failed(message) => unavailable("error", None, message.as_str()),
    })
}

fn first_build(progress: Progress) -> Json {
    unavailable(
        "indexing",
        Some(progress),
        "Первичная индексация в процессе",
    )
}

impl Repo {
    /// Папки может ещё не быть: остальные репозитории от этого не страдают.
    pub fn new(place: &Place, watch: Arc<Watch>) -> Repo {
        let root = home::canonical(place.dir.as_str());
        if !std::path::Path::new(root.as_str()).is_dir() {
            log::error(format!(
                "папки {root} нет или она недоступна: проверьте path. Остальные базы работают"
            ));
        }
        log::info(format!("MCP repo: {} -> {root}", place.alias));
        let mut options = ci_index::default_options();
        if let Some(bytes) = place.max_code_file_size {
            options.max_code_file_size = bytes;
        }
        let live = Live {
            language: languages::language_of(&place.language, root.as_str()),
            git: place.git.clone(),
            port: place.port,
        };
        Repo {
            alias: place.alias.clone(),
            root,
            options,
            watch,
            board: Mutex::new(Board {
                asked: 0,
                since: None,
                done: 0,
                phase: Phase::Opening,
                snapshot: None,
                live,
                unread: None,
                called: Instant::now(),
                is_stopping: false,
            }),
            changed: Condvar::new(),
        }
    }

    pub fn live(&self) -> Live {
        lock_of(&self.board).live.clone()
    }

    /// Применяет настройки из перечитанного `daemon.toml`. `true` — сменился язык.
    pub fn set_live(&self, live: Live) -> bool {
        let mut board = lock_of(&self.board);
        let is_renamed = board.live.language != live.language;
        board.live = live;
        if is_renamed {
            // Данные языка были от прежнего: снимок соберёт следующий проход.
            board.snapshot = None;
        }
        is_renamed
    }

    /// Последний снимок без проверки свежести.
    pub fn last(&self) -> Option<Snapshot> {
        lock_of(&self.board).snapshot.clone()
    }

    /// Состояние папки, которую ведёт сам сервер, для `health`.
    pub fn own_status(&self) -> PathInfo {
        let board = lock_of(&self.board);
        let (status, progress, error) = match &board.phase {
            Phase::Opening => (PathStatus::NotStarted, None, None),
            Phase::Ready => (PathStatus::Ready, None, None),
            Phase::Extras(progress) => (PathStatus::ReindexingExtras, Some(*progress), None),
            Phase::Batch(progress) => (PathStatus::ReindexingBatch, Some(*progress), None),
            Phase::Building(progress) => (PathStatus::InitialIndexing, Some(*progress), None),
            Phase::NotStarted(message) | Phase::Closed(message) => {
                (PathStatus::NotStarted, None, Some(message.clone()))
            }
            Phase::Failed(message) => (PathStatus::Error, None, Some(message.clone())),
        };
        PathInfo {
            path: self.root.clone(),
            status,
            progress,
            error,
            last_ready_at: None,
            unread_files: board.unread.clone(),
        }
    }

    /// Просит проход и ничего не ждёт.
    pub fn warm(&self) {
        let mut board = lock_of(&self.board);
        board.asked += 1;
        self.changed.notify_all();
    }

    /// Свежий индекс или ответ, который надо отдать вместо данных. `wait` — сколько ждать,
    /// пока применяются изменения, `is_patient` — ждать ли первое построение без предела.
    pub fn ask(&self, step: Step, wait: Duration, is_patient: bool) -> Result<Snapshot, Json> {
        let started = Instant::now();
        loop {
            let (phase, snapshot) = self.pass(started, is_patient);
            match (refusal(&phase, step), snapshot) {
                (None, Some(snapshot)) => return Ok(snapshot),
                (None, None) => {}
                (Some(answer), _) => {
                    let is_passing = match phase {
                        Phase::Batch(_) | Phase::Extras(_) => true,
                        Phase::Building(_) | Phase::NotStarted(_) => is_patient,
                        _ => false,
                    };
                    if !is_passing || (!is_patient && started.elapsed() >= wait) {
                        return Err(answer);
                    }
                }
            }
            std::thread::sleep(POLL);
        }
    }

    /// Ждёт прохода, который начнётся после этой просьбы.
    fn pass(&self, started: Instant, is_patient: bool) -> (Phase, Option<Snapshot>) {
        let mut board = lock_of(&self.board);
        board.called = Instant::now();
        board.asked += 1;
        board.since = board.since.max(Some(started));
        let mine = board.asked;
        self.changed.notify_all();
        while board.done < mine && !board.is_stopping {
            let left = if is_patient {
                PATIENCE
            } else {
                PATIENCE.saturating_sub(started.elapsed())
            };
            if left.is_zero() {
                // Проход ещё идёт: либо первое построение, либо большое обновление.
                let phase = match &board.phase {
                    Phase::Opening | Phase::Building(_) => Phase::Building(Progress::default()),
                    _ if board.snapshot.is_none() => Phase::Building(Progress::default()),
                    _ => Phase::Batch(Progress::default()),
                };
                return (phase, None);
            }
            board = match self.changed.wait_timeout(board, left) {
                Ok((board, _)) => board,
                Err(error) => error.into_inner().0,
            };
        }
        (board.phase.clone(), board.snapshot.clone())
    }

    /// Отпускает индекс, который вот-вот сменится.
    fn forget(&self) {
        lock_of(&self.board).snapshot = None;
    }

    pub fn stop(&self) {
        lock_of(&self.board).is_stopping = true;
        self.changed.notify_all();
    }
}

/// Запускает поток папки. Алиаса в имени потока нет: на нулевом знаке `spawn` паникует.
pub fn start(repo: Arc<Repo>) -> std::io::Result<std::thread::JoinHandle<()>> {
    std::thread::Builder::new()
        .name("repo".to_string())
        .stack_size(STACK)
        .spawn(move || run(&repo))
}

fn run(repo: &Repo) {
    let mut keeping = Keeping {
        repo,
        since: Instant::now(),
        origin: Origin::Nothing,
        was_tracked: false,
        current: None,
        extra: None,
        extra_files: Default::default(),
        checked: None,
        marks: Marks::default(),
        cost: Duration::ZERO,
        edited: Instant::now(),
        told: String::new(),
        catching_up: None,
    };
    loop {
        let mut board = lock_of(&repo.board);
        if !board.is_stopping && board.asked == board.done {
            board = match repo.changed.wait_timeout(board, TICK) {
                Ok((board, _)) => board,
                Err(error) => error.into_inner().0,
            };
        }
        if board.is_stopping {
            break;
        }
        let asked = board.asked;
        if asked == board.done {
            let idle = board.called.elapsed();
            drop(board);
            keeping.tick(idle);
            continue;
        }
        keeping.since = board.since.take().unwrap_or_else(Instant::now);
        let live = board.live.clone();
        let is_stale = board.snapshot.is_none();
        drop(board);
        if is_stale {
            keeping.current = None;
            keeping.extra = None;
        }
        let phase = keeping.pass(&live);
        if let Phase::Failed(message) = &phase {
            keeping.tell(message);
        } else {
            keeping.told = String::new();
        }
        let snapshot = keeping.snapshot(&phase);
        let mut board = lock_of(&repo.board);
        board.done = asked;
        board.phase = phase;
        if board.live == live {
            if snapshot.is_some() {
                board.snapshot = snapshot;
            }
        } else {
            // Настройки сменились во время прохода.
            board.snapshot = None;
        }
        repo.changed.notify_all();
    }
    keeping.finish();
    let mut board = lock_of(&repo.board);
    board.done = board.asked;
    repo.changed.notify_all();
}

/// Откуда берётся индекс.
enum Origin {
    Nothing,
    /// Его пишет демон.
    Daemon(Follower),
    /// Его ведёт этот поток.
    Own(Box<Keeper>),
}

/// Хозяйство потока папки.
struct Keeping<'a> {
    repo: &'a Repo,
    /// Когда пришёл последний вызов, которому отвечает этот проход.
    since: Instant,
    origin: Origin,
    /// Вёл ли папку демон. Убранная после этого из `daemon.toml` папка закрыта для вызовов.
    was_tracked: bool,
    /// Нынешний индекс и данные языка к нему; `None` — их надо собрать.
    current: Option<Snapshot>,
    /// Прежние данные языка: по ним новые считаются быстрее.
    extra: Option<Arc<Extra>>,
    /// Файлы данных 1С, из которых взяты данные в `current`: демон меняет их и без индекса.
    extra_files: extra::Stamps,
    /// Когда папка последний раз сверялась с диском и сколько это заняло.
    checked: Option<Instant>,
    marks: Marks,
    cost: Duration,
    edited: Instant,
    /// Ошибка, о которой журнал уже знает.
    told: String,
    /// Индекс демона, который ещё отстаёт от своего, и с каких пор свой стоит на месте.
    catching_up: Option<(Follower, Instant)>,
}

impl<'a> Keeping<'a> {
    fn root(&self) -> &'a str {
        self.repo.root.as_str()
    }

    fn info(&self, message: &str) {
        log::info(format!("[{}] {message}", self.repo.alias));
    }

    fn warn(&self, message: &str) {
        log::warn(format!("[{}] {message}", self.repo.alias));
    }

    fn tell(&mut self, message: &str) {
        if self.told != message {
            self.warn(message);
            self.told = message.to_string();
        }
    }

    /// Проход по просьбе вызова.
    fn pass(&mut self, live: &Live) -> Phase {
        match self.repo.watch.status(self.root(), self.since.elapsed()) {
            Ok(info) if is_tracked(&info) => {
                self.was_tracked = true;
                self.follow(&info, live)
            }
            Ok(_) if self.was_tracked => self.close(),
            Err(Trouble::Failed(message)) => match &self.origin {
                Origin::Own(_) => self.keep(live, true),
                _ => Phase::Failed(message),
            },
            // Демона нет или он не знает этой папки.
            _ => self.keep(live, true),
        }
    }

    /// Папку ведёт демон.
    fn follow(&mut self, info: &PathInfo, live: &Live) -> Phase {
        self.hand_over();
        let phase = phase_of(info, self.root());
        let is_readable = match &phase {
            Phase::Ready | Phase::Extras(_) => true,
            Phase::Batch(_) => return phase,
            _ => false,
        };
        if !is_readable {
            self.catching_up = None;
            // Пока демон готовит папку, отвечать можно по индексу, который уже есть. Демон,
            // убитый и запущенный снова, тоже готовит её заново: вызовы идут по своему индексу,
            // как без демона, а не получают «идёт индексация».
            let is_preparing = matches!(phase, Phase::Building(_) | Phase::NotStarted(_));
            return match &self.origin {
                Origin::Own(_) => self.keep(live, false),
                Origin::Daemon(_) if is_preparing => self.keep(live, false),
                _ => phase,
            };
        }
        if matches!(self.origin, Origin::Own(_)) {
            if let Some(phase) = self.wait_for_daemon(live, &phase) {
                return phase;
            }
        }
        if !matches!(self.origin, Origin::Daemon(_)) {
            self.origin = Origin::Daemon(Follower::new(self.root()));
            self.current = None;
            self.repo.forget();
        }
        let Origin::Daemon(follower) = &mut self.origin else {
            return phase;
        };
        let extra_files = extra::stamps(self.repo.root.as_str());
        if extra_files != self.extra_files {
            // Данные 1С демон пересчитывает и без нового индекса.
            self.current = None;
            self.repo.forget();
        }
        let index = match follower.follow() {
            Ok((index, is_changed)) => {
                if is_changed {
                    self.current = None;
                    self.repo.forget();
                }
                index
            }
            Err(error) => {
                let file = changes::index_file(self.root());
                return Phase::Failed(format!("индекс {file} не прочитан: {error}"));
            }
        };
        let mut is_damaged = false;
        if let Some(current) = &mut self.current {
            is_damaged = current.extra.is_damaged();
            if !is_damaged {
                // Индекс могли записать заново с тем же содержимым.
                current.index = index;
                return phase;
            }
        }
        // Демон мог начать новую работу уже после своего ответа, и данные языка на диске
        // тогда ещё от прежнего индекса.
        let is_ready = phase == Phase::Ready
            && match self.repo.watch.status(self.root(), self.since.elapsed()) {
                Ok(again) => again.status == PathStatus::Ready,
                Err(_) => true,
            };
        if !is_ready && Extra::applies(&index, live.language.as_deref()) {
            return match phase {
                Phase::Ready => Phase::Extras(Progress::default()),
                phase => phase,
            };
        }
        let language = live.language.as_deref();
        let opened = if is_damaged {
            Extra::open(&index, self.root(), language)
        } else {
            Extra::follow(&index, self.root(), language)
        };
        match opened {
            Ok(extra) => {
                self.current = Some(Snapshot {
                    index,
                    extra: Arc::new(extra),
                });
                self.extra_files = extra_files;
                phase
            }
            Err(message) => Phase::Failed(message),
        }
    }

    /// Папку вёл этот поток, демон снова готов. Его индекс мог быть сверен с диском раньше
    /// своего: тогда переход на него вернул бы файлы на прежние версии. Пока так, вызовы идут
    /// по своему индексу, который стоит на месте и не уходит дальше демона; раз в
    /// `CATCH_UP_TIME` он всё же сверяется с диском. `None` — переходить можно.
    fn wait_for_daemon(&mut self, live: &Live, phase: &Phase) -> Option<Phase> {
        let root = self.repo.root.clone();
        let (follower, since) = self
            .catching_up
            .get_or_insert_with(|| (Follower::new(root.as_str()), Instant::now()));
        let since = *since;
        let theirs = match follower.follow() {
            Ok((index, _)) => index,
            Err(_) => {
                self.catching_up = None;
                return Some(self.keep(live, false));
            }
        };
        let ours = match (&self.current, &mut self.origin) {
            (Some(current), _) => current.index.clone(),
            (None, Origin::Own(keeper)) => match keeper.index() {
                Ok(index) => index,
                Err(_) => return None,
            },
            _ => return None,
        };
        if !is_behind(&ours, &theirs, root.as_str()) {
            self.catching_up = None;
            self.info("индекс демона догнал свой: вызовы идут по нему");
            return None;
        }
        if self.current.is_none() || since.elapsed() >= CATCH_UP_TIME {
            self.catching_up = None;
            return Some(self.keep(live, false));
        }
        Some(match phase {
            Phase::Extras(_) => Phase::Ready,
            phase => phase.clone(),
        })
    }

    /// Папку убрали из настроек демона: её индекс больше не отдаётся.
    fn close(&mut self) -> Phase {
        self.hand_over();
        self.origin = Origin::Nothing;
        self.current = None;
        self.extra = None;
        self.repo.forget();
        Phase::Closed(format!(
            "Путь {} не отслеживается демоном. Добавьте его в daemon.toml и вызовите \
             'code-index daemon reload'.",
            self.root()
        ))
    }

    /// Отдаёт демону право писать индекс.
    fn hand_over(&mut self) {
        if let Origin::Own(keeper) = &mut self.origin {
            if keeper.is_writer() {
                let _ = keeper.flush();
                keeper.release();
                self.info("папку ведёт демон: индекс теперь пишет он");
            }
        }
    }

    /// Папку ведёт этот поток. `may_write` — можно ли занять блокировку.
    fn keep(&mut self, live: &Live, may_write: bool) -> Phase {
        let outcome = match &self.origin {
            Origin::Own(_) => self.check(may_write),
            _ => self.open(may_write),
        };
        if let Err(message) = outcome {
            return Phase::Failed(message);
        }
        if let Origin::Own(keeper) = &self.origin {
            lock_of(&self.repo.board).unread = unread::list(keeper.unread().iter());
        }
        match self.count_extra(live) {
            Ok(()) => Phase::Ready,
            Err(message) => Phase::Failed(message),
        }
    }

    fn open(&mut self, may_write: bool) -> Result<(), String> {
        let root = self.root();
        if !std::path::Path::new(root).is_dir() {
            return Err(format!(
                "папки {root} нет или она недоступна: проверьте path в daemon.toml"
            ));
        }
        let started = Instant::now();
        self.set_building();
        let lock = if may_write { self.acquire() } else { None };
        let mut keeper = Keeper::new(root, self.repo.options.clone(), lock);
        let is_built = match keeper.start() {
            Ok(is_built) => is_built,
            Err(message) => {
                keeper.release();
                return Err(message);
            }
        };
        let count = keeper.index()?.files.len();
        self.info(
            format!(
                "{}: {} за {}",
                if is_built {
                    "индекс построен"
                } else {
                    "индекс сверен с диском"
                },
                human::files(count),
                human::millis(started.elapsed().as_millis())
            )
            .as_str(),
        );
        self.origin = Origin::Own(Box::new(keeper));
        self.current = None;
        self.extra = None;
        self.edited = Instant::now();
        self.checked = Some(Instant::now());
        Ok(())
    }

    fn set_building(&self) {
        let mut board = lock_of(&self.repo.board);
        if board.phase == Phase::Opening {
            board.phase = Phase::Building(Progress::default());
        }
    }

    fn acquire(&mut self) -> Option<lock::Lock> {
        let message = match lock::acquire_index(self.root()) {
            Ok(lock) => return Some(lock),
            Err(LockError::Failed(message)) => format!("индекс не будет сохранён: {message}"),
            Err(busy) => format!("индекс пишет другой процесс, отвечаю без сохранения: {busy}"),
        };
        self.tell(message.as_str());
        None
    }

    /// Сверяет папку с индексом, если прошлая сверка была не только что.
    fn check(&mut self, may_write: bool) -> Result<(), String> {
        if let Some(checked) = self.checked {
            let least = self.cost.saturating_mul(CHECK_SHARE);
            let is_fresh = checked.elapsed() < CHECK_INTERVAL.max(least);
            if self.told.is_empty() && is_fresh && self.marks.hold() {
                return Ok(());
            }
        }
        let started = Instant::now();
        let is_writer = match &self.origin {
            Origin::Own(keeper) => keeper.is_writer(),
            _ => true,
        };
        // Прежний владелец мог уйти: тогда индекс дальше пишет этот процесс.
        let lock = if may_write && !is_writer {
            lock::acquire_index(self.root()).ok()
        } else {
            None
        };
        let Origin::Own(keeper) = &mut self.origin else {
            return Ok(());
        };
        if let Some(lock) = lock {
            keeper.become_writer(lock);
        }
        let marks = self.marks.again();
        let checked = keeper.check();
        // Перечитывание изменившегося не в счёт: иначе после большой правки ответы долго
        // оставались бы прежними.
        self.cost = started.elapsed();
        let outcome = match checked {
            Ok(pending) if pending.is_empty() => {
                self.marks = marks;
                Ok(0)
            }
            Ok(pending) => {
                self.marks = self.marks.with(self.repo.root.as_str(), &pending);
                self.current = None;
                self.repo.forget();
                refresh(keeper)
            }
            Err(message) => Err(message),
        };
        self.checked = Some(Instant::now());
        let count = outcome?;
        if count > 0 {
            self.edited = Instant::now();
            self.info(
                format!(
                    "индекс обновлён за {}, изменений: {count}",
                    human::millis(started.elapsed().as_millis())
                )
                .as_str(),
            );
        }
        Ok(())
    }

    /// Считает данные языка к нынешнему индексу.
    fn count_extra(&mut self, live: &Live) -> Result<(), String> {
        let extra_files = extra::stamps(self.root());
        let Origin::Own(keeper) = &mut self.origin else {
            return Ok(());
        };
        // Файл записал другой процесс: `enrich` добавляет слова, не меняя самого индекса.
        let is_written = extra_files != self.extra_files;
        if let Some(current) = &mut self.current {
            if is_written {
                self.extra_files = extra_files;
                let extra = add_new_words(&current.extra, &current.index, &self.repo);
                self.extra = Some(extra.clone());
                current.extra = extra;
            }
            return Ok(());
        }
        let index = keeper.index()?;
        let refreshed = match &self.extra {
            Some(extra) => match extra.refreshed(&index, live.language.as_deref())? {
                Some(extra) => Some(extra),
                // Прежние данные годятся, и на диске они есть.
                None => {
                    keeper.confirm_extra(extra, &index);
                    let extra = if is_written {
                        add_new_words(extra, &index, &self.repo)
                    } else {
                        extra.clone()
                    };
                    self.extra_files = extra_files;
                    self.extra = Some(extra.clone());
                    self.current = Some(Snapshot { index, extra });
                    return Ok(());
                }
            },
            None => None,
        };
        let mut extra = match refreshed {
            Some(extra) => extra,
            None => Extra::open(&index, self.repo.root.as_str(), live.language.as_deref())?,
        };
        self.extra_files = extra_files;
        if keeper.is_writer() {
            if let Err(error) = extra.save(&index) {
                log::warn(format!(
                    "[{}] данные языка не сохранены: {error}",
                    self.repo.alias
                ));
            }
            self.extra_files = extra::stamps(self.repo.root.as_str());
        }
        keeper.watch_extra(&extra, &index);
        let extra = Arc::new(extra);
        self.extra = Some(extra.clone());
        self.current = Some(Snapshot { index, extra });
        // Построение занимает сотни мегабайт, а ответам нужны десятки.
        ci_memory::release();
        Ok(())
    }

    /// Снимок для вызовов. Без данных языка он годится только для ступени `Text`.
    fn snapshot(&self, phase: &Phase) -> Option<Snapshot> {
        match (phase, &self.current, &self.origin) {
            (Phase::Ready | Phase::Extras(_), Some(current), _) => Some(current.clone()),
            (Phase::Extras(_), None, Origin::Daemon(follower)) => Some(Snapshot {
                index: follower.current()?,
                extra: Arc::new(Extra::empty()),
            }),
            _ => None,
        }
    }

    /// Работа без просьб.
    fn tick(&mut self, idle: Duration) {
        let is_writer = match &self.origin {
            Origin::Own(keeper) => keeper.is_writer(),
            _ => false,
        };
        if is_writer {
            if let Ok(info) = self.repo.watch.status(self.root(), Duration::ZERO) {
                if is_tracked(&info) {
                    self.hand_over();
                }
            }
        }
        if let Origin::Own(keeper) = &mut self.origin {
            let quiet = self.edited.elapsed();
            let least = keeper.next_save_cost().saturating_mul(QUIET_SHARE);
            if keeper.is_writer()
                && quiet >= QUIET_TIME
                && quiet >= least
                && keeper.has_changes_file()
                && !keeper.is_retry_early(QUIET_TIME, QUIET_SHARE)
            {
                let _ = keeper.flush();
            }
        }
        if idle >= IDLE_TIME {
            self.rest();
        }
    }

    /// Освобождает память: следующий вызов прочитает индекс с диска.
    fn rest(&mut self) {
        let is_freed = match &mut self.origin {
            Origin::Nothing => false,
            Origin::Daemon(_) => true,
            Origin::Own(keeper) => {
                keeper.rest();
                !keeper.is_loaded()
            }
        };
        if !is_freed {
            return;
        }
        if matches!(self.origin, Origin::Daemon(_)) {
            self.origin = Origin::Nothing;
        }
        self.current = None;
        self.extra = None;
        self.repo.forget();
        ci_memory::release();
    }

    fn finish(self) {
        if let Origin::Own(keeper) = self.origin {
            let _ = keeper.finish();
        }
    }
}

/// Данные `extra` со словами, которые записал в папку другой процесс.
fn add_new_words(extra: &Arc<Extra>, index: &Index, repo: &Repo) -> Arc<Extra> {
    match extra.with_new_words(index) {
        Ok(Some(extra)) => {
            ci_memory::release();
            Arc::new(extra)
        }
        Ok(None) => extra.clone(),
        Err(error) => {
            log::warn(format!(
                "[{}] новые слова процедур не прочитаны: {error}",
                repo.alias
            ));
            extra.clone()
        }
    }
}

/// Перечитывает изменившееся. Возвращает число изменений.
fn refresh(keeper: &mut Keeper) -> Result<usize, String> {
    let stats = keeper.refresh()?;
    keeper.publish();
    Ok(stats.added + stats.changed + stats.removed)
}
