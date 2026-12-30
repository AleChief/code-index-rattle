//! Демон целиком: блокировка, настройки, HTTP, по потоку на папку, перечитывание настроек.

use crate::budget::Budget;
use crate::human;
use crate::ipc::{ReloadReport, RuntimeInfo};
use crate::keeper::project_config;
use crate::languages;
use crate::lock;
use crate::log;
use crate::pretty;
use crate::server::{self, Command, Shared};
use crate::signal::Signal;
use crate::state::State;
use crate::targets::Targets;
use crate::worker::{self, Job, Limiter};
use crate::{changes, clock};
use ci_config::daemon::{self, IndexerSection, PathEntry};
use ci_config::home;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

/// Как часто проверяется `daemon.toml`. Правка применяется, если файл не менялся один такой шаг.
const TICK: Duration = Duration::from_millis(500);
const PULSE_INTERVAL: Duration = Duration::from_secs(60);
/// Сколько `reload` ждёт, пока прежний поток папки закончит работу.
const STOP_TIME: Duration = Duration::from_secs(5);
/// И сколько — пока папки заметят новый `config.json`.
const NOTICE_TIME: Duration = Duration::from_secs(1);
/// Сколько остановка демона ждёт папки.
const FINISH_TIME: Duration = Duration::from_secs(30);
/// Разбор глубоко вложенного кода идёт на стеке потока.
const STACK: usize = 32 * 1024 * 1024;

/// Папка, за которой следит поток.
struct Folder {
    root: String,
    /// Настройки, с которыми поток запущен.
    entry: PathEntry,
    indexer: IndexerSection,
    /// `config.json` проекта, о котором уже сообщено.
    project: Option<String>,
    signal: Arc<Signal>,
    thread: JoinHandle<()>,
}

struct Runner {
    shared: Arc<Shared>,
    folders: Vec<Folder>,
    /// Потоки убранных папок, которые ещё не закончили работу.
    stopping: Vec<(String, JoinHandle<()>)>,
    config_file: String,
    limiter: Arc<Limiter>,
    budget: Arc<Budget>,
    most_initial: usize,
    /// Не все папки взяты под слежение: прежний поток не успел закончить. Попытка повторяется.
    is_unfinished: bool,
    targets: Arc<Targets>,
}

/// Запускает демона и возвращается только после его остановки.
///
/// # Ошибки
///
/// Демон уже работает, настройки не читаются или адрес занят. Причина есть и в журнале.
pub fn run(version: &str) -> Result<(), String> {
    let (level, file) = match (daemon::load_or_default(), home::daemon_log()) {
        (Ok(config), Ok(file)) => (config.daemon.log_level, Some(file)),
        (Err(_), Ok(file)) => (log::DEFAULT_LEVEL.to_string(), Some(file)),
        (_, Err(_)) => (log::DEFAULT_LEVEL.to_string(), None),
    };
    if let Err(message) = log::start(file.as_deref(), level.as_str()) {
        log::warn(message);
    }
    log::info(format!(
        "Запуск фонового демона code-index {version} (PID {}), уровень журнала «{level}»",
        std::process::id()
    ));
    if let Some(file) = file {
        log::info(format!("журнал демона: {file}"));
    }
    let outcome = run_locked(version);
    if let Err(message) = &outcome {
        log::error(format!("демон не запущен: {message}"));
    }
    outcome
}

fn run_locked(version: &str) -> Result<(), String> {
    home::ensure_directory()?;
    let lock = match lock::acquire(home::pid_file()?.as_str(), "Демон code-index") {
        Ok(lock) => lock,
        Err(error) => return Err(error.to_string()),
    };
    let outcome = serve(version);
    lock.release();
    outcome
}

fn serve(version: &str) -> Result<(), String> {
    let mut config = daemon::load_or_default()?;
    let config_file = home::config_file()?;
    log::info(format!(
        "конфиг: {config_file} (папок: {})",
        config.paths.len()
    ));
    languages::fill(config_file.as_str(), &mut config);

    let host = match config.daemon.http_host.parse::<IpAddr>() {
        Ok(host) => host,
        Err(_) => IpAddr::V4(Ipv4Addr::LOCALHOST),
    };
    let address = SocketAddr::new(host, config.daemon.http_port);
    let mut http = ci_http::Config::new();
    http.log = |text: &str| log::debug(format!("HTTP: {text}"));
    let server = match ci_http::Server::bind(address, http) {
        Ok(server) => server,
        Err(error) => return Err(format!("не удалось занять адрес {address}: {error}")),
    };
    let address = server.address();
    let runtime_file = home::runtime_file()?;
    let info = RuntimeInfo {
        pid: std::process::id(),
        version: version.to_string(),
        http_host: address.ip().to_string(),
        http_port: address.port(),
        started_at: clock::rfc3339(SystemTime::now()),
    };
    if let Err(error) = std::fs::write(
        runtime_file.as_str(),
        pretty::print(&info.to_json()).as_str(),
    ) {
        return Err(format!("{runtime_file}: {error}"));
    }
    log::info(format!("HTTP health-IPC: http://{address}"));

    let (sender, commands) = channel();
    let shared = Arc::new(Shared {
        version: version.to_string(),
        state: State::new(),
        signals: Mutex::new(Vec::new()),
        commands: Mutex::new(sender),
    });
    // До первого ответа: иначе только что запущенный демон покажет пустой список папок.
    let mut wanted = Vec::new();
    for entry in &config.paths {
        wanted.push(home::canonical(entry.path.as_str()));
    }
    shared.state.apply(wanted.as_slice());
    let stopper = server.stopper();
    let served = Arc::clone(&shared);
    let http_thread = thread::spawn(move || {
        server.run(served, server::handle);
    });

    let mut runner = Runner {
        shared,
        folders: Vec::new(),
        stopping: Vec::new(),
        config_file,
        limiter: Arc::new(Limiter::new(config.daemon.max_concurrent_initial)),
        budget: Arc::new(Budget::new()),
        most_initial: config.daemon.max_concurrent_initial,
        is_unfinished: false,
        targets: Arc::new(Targets::new(config.cache_targets.as_slice())),
    };
    if !runner.targets.urls().is_empty() {
        log::info(format!(
            "сброс кэша выдачи: настроено адресов — {}",
            runner.targets.urls().len()
        ));
    }
    for entry in config.paths {
        runner.launch(entry, config.indexer.clone());
    }

    runner.work(&commands);
    // Опоздавшие команды получают отказ сразу, а не ждут, пока папки закончат работу.
    drop(commands);

    log::info("остановка worker'ов...".to_string());
    let started = runner.shared.state.started;
    runner.stop();
    stopper.stop();
    if http_thread.join().is_err() {
        log::error("HTTP-сервер завершился с ошибкой".to_string());
    }
    let _ = std::fs::remove_file(runtime_file.as_str());
    let uptime = match started.elapsed() {
        Ok(time) => time.as_secs(),
        Err(_) => 0,
    };
    log::info(format!(
        "демон остановлен, время работы {}",
        human::duration(uptime)
    ));
    Ok(())
}

impl Runner {
    /// Выполняет команды и следит за `daemon.toml`, пока не попросят остановиться.
    fn work(&mut self, commands: &Receiver<Command>) {
        let config_file = self.config_file.clone();
        let mut seen = changes::stamp(config_file.as_str());
        let mut applied = seen;
        if seen.is_none() {
            log::warn(format!(
                "{config_file} отсутствует; демон сохранит текущий набор каталогов и применит файл после создания"
            ));
        }
        log::info(format!(
            "демон отслеживает изменения {config_file} (задержка {} мс)",
            TICK.as_millis()
        ));
        let mut pulsed = Instant::now();
        loop {
            match commands.recv_timeout(TICK) {
                Ok(Command::Reload(reply)) => {
                    applied = changes::stamp(config_file.as_str());
                    seen = applied;
                    let _ = reply.send(self.reload());
                }
                Ok(Command::Stop(reply)) => {
                    let _ = reply.send(());
                    return;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            self.reap();
            if self.is_unfinished && self.stopping.is_empty() {
                self.reload_by_file();
            }
            let now = changes::stamp(config_file.as_str());
            // Пропавший файл ничего не меняет: редактор пишет его заново.
            if now.is_some() && now == seen && now != applied {
                applied = now;
                self.reload_by_file();
            }
            seen = now;
            if pulsed.elapsed() >= PULSE_INTERVAL {
                pulsed = Instant::now();
                for line in self.shared.state.pulse() {
                    log::info(line);
                }
            }
        }
    }

    fn reload_by_file(&mut self) {
        let report = self.reload();
        let added = report.added.join(", ");
        let removed = report.removed.join(", ");
        if report.reloaded {
            log::info(format!(
                "daemon.toml применён: добавлено [{added}], убрано [{removed}]"
            ));
        } else {
            log::warn(format!(
                "daemon.toml не применён полностью: добавлено [{added}], убрано [{removed}], ошибка: {}",
                report.error.unwrap_or_default()
            ));
        }
    }

    fn launch(&mut self, entry: PathEntry, indexer: IndexerSection) {
        let root = home::canonical(entry.path.as_str());
        if self.folder(root.as_str()).is_some() {
            return;
        }
        let signal = Arc::new(Signal::new());
        let job = Job {
            root: root.clone(),
            entry: entry.clone(),
            indexer: indexer.clone(),
            shared: Arc::clone(&self.shared),
            signal: Arc::clone(&signal),
            limiter: Arc::clone(&self.limiter),
            budget: Arc::clone(&self.budget),
            targets: Arc::clone(&self.targets),
        };
        let project = project_config(root.as_str());
        let started = thread::Builder::new()
            .name("folder".to_string())
            .stack_size(STACK)
            .spawn(move || worker::run(job));
        let thread = match started {
            Ok(thread) => thread,
            Err(error) => {
                let message = format!("поток папки не запущен: {error}");
                log::error(format!("[{root}] {message}"));
                self.shared.state.set_error(root.as_str(), message.as_str());
                return;
            }
        };
        self.folders.push(Folder {
            root,
            entry,
            indexer,
            project,
            signal,
            thread,
        });
        self.publish_signals();
    }

    /// Сигналы нужны HTTP: `/path-status` просит папку свериться с диском.
    fn publish_signals(&self) {
        let mut signals = Vec::new();
        for folder in &self.folders {
            signals.push((folder.root.clone(), Arc::clone(&folder.signal)));
        }
        match self.shared.signals.lock() {
            Ok(mut known) => *known = signals,
            Err(error) => *error.into_inner() = signals,
        }
    }

    fn folder(&self, root: &str) -> Option<usize> {
        let mut at = 0;
        while at < self.folders.len() {
            if self.folders[at].root.as_str() == root {
                return Some(at);
            }
            at += 1;
        }
        None
    }

    fn reload(&mut self) -> ReloadReport {
        let config = match daemon::load(self.config_file.as_str()) {
            Ok(config) => config,
            Err(message) => {
                return ReloadReport {
                    error: Some(format!("Не удалось перечитать конфиг: {message}")),
                    ..ReloadReport::default()
                };
            }
        };
        let mut wanted = Vec::new();
        for entry in &config.paths {
            wanted.push(home::canonical(entry.path.as_str()));
        }
        let change = self.shared.state.apply(wanted.as_slice());
        for root in &change.removed {
            if let Some(at) = self.folder(root.as_str()) {
                let folder = self.folders.remove(at);
                folder.signal.stop();
                self.stopping.push((folder.root, folder.thread));
            }
        }
        self.publish_signals();
        if config.daemon.max_concurrent_initial != self.most_initial {
            self.most_initial = config.daemon.max_concurrent_initial;
            self.limiter = Arc::new(Limiter::new(self.most_initial));
        }
        // Уже работающие потоки сообщают по прежним адресам, как и в оригинале.
        self.targets = Arc::new(Targets::new(config.cache_targets.as_slice()));

        self.is_unfinished = false;
        let mut errors = Vec::new();
        let mut report = ReloadReport::default();
        let mut asked = Vec::new();
        for entry in config.paths {
            let root = home::canonical(entry.path.as_str());
            // Без потока папка бывает и не новая: прошлый раз он не запустился.
            if change.added.contains(&root) || self.folder(root.as_str()).is_none() {
                match self.wait_stopping(root.as_str()) {
                    Ok(()) => self.launch(entry, config.indexer.clone()),
                    Err(message) => {
                        self.is_unfinished = true;
                        errors.push(message);
                        wanted.retain(|path| *path != root);
                    }
                }
            } else if let Some(at) = self.folder(root.as_str()) {
                compare(&self.folders[at], &entry, &config.indexer, &mut report);
                if let Some(wanted) = self.apply_project(at, &mut errors, &mut report) {
                    asked.push((Arc::clone(&self.folders[at].signal), wanted));
                }
            }
        }
        // Состояние меняет сам поток папки. Ответ ждёт его, чтобы «готово» после `reload` не
        // относилось к прежним настройкам.
        let started = Instant::now();
        for (signal, wanted) in asked {
            signal.wait_check(wanted, NOTICE_TIME.saturating_sub(started.elapsed()));
        }
        if !errors.is_empty() {
            self.shared.state.apply(wanted.as_slice());
        }
        for action in &report.restart_required {
            log::warn(action.clone());
        }
        if !change.added.is_empty() || !change.removed.is_empty() {
            report.restart_required.push(
                "serve: список алиасов снят при старте — перезапустите serve (режим --path) или вызовите /reload (федеративный режим)"
                    .to_string(),
            );
        }
        report.reloaded = errors.is_empty();
        report.added = change.added;
        report.removed = change.removed;
        report.unchanged = change.unchanged;
        if !errors.is_empty() {
            report.error = Some(errors.join("; "));
        }
        report
    }

    /// Новый `config.json` поток папки замечает сам: здесь его будят и сообщают об этом.
    /// Возвращает номер сверки, которой стоит дождаться.
    fn apply_project(
        &mut self,
        at: usize,
        errors: &mut Vec<String>,
        report: &mut ReloadReport,
    ) -> Option<u64> {
        let folder = &mut self.folders[at];
        let project = project_config(folder.root.as_str());
        if project == folder.project {
            return None;
        }
        let mut problems = Vec::new();
        let options = ci_index::default_options();
        match ci_index::config::load(folder.root.as_str(), &options, &mut problems) {
            Ok(_) => {
                folder.project = project;
                report.restarted.push(folder.root.clone());
                folder.signal.wake()
            }
            Err(error) => {
                errors.push(format!(
                    "{}: .code-index/config.json не применён, действуют прежние настройки: {error}",
                    folder.root
                ));
                None
            }
        }
    }

    /// Папку снова добавили, а её прежний поток ещё дописывает индекс.
    fn wait_stopping(&mut self, root: &str) -> Result<(), String> {
        let started = Instant::now();
        loop {
            self.reap();
            let mut is_busy = false;
            for (path, _) in &self.stopping {
                if path.as_str() == root {
                    is_busy = true;
                }
            }
            if !is_busy {
                return Ok(());
            }
            if started.elapsed() >= STOP_TIME {
                return Err(format!(
                    "Каталог {root} ещё завершает прежнюю задачу; новая задача не запущена, повторите reload"
                ));
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// Прибирает потоки, которые закончили работу.
    fn reap(&mut self) {
        let mut at = 0;
        while at < self.stopping.len() {
            if self.stopping[at].1.is_finished() {
                let (root, thread) = self.stopping.remove(at);
                join(root.as_str(), thread);
                log::info(format!("каталог {root} больше не отслеживается"));
            } else {
                at += 1;
            }
        }
    }

    /// Ждёт, пока потоки папок допишут индексы. Построение не прерывается, поэтому слишком
    /// долгое бросается: прежний индекс на диске остаётся целым.
    fn stop(self) {
        for folder in &self.folders {
            folder.signal.stop();
        }
        let started = Instant::now();
        let mut threads = self.stopping;
        for folder in self.folders {
            threads.push((folder.root, folder.thread));
        }
        for (root, thread) in threads {
            while !thread.is_finished() && started.elapsed() < FINISH_TIME {
                thread::sleep(Duration::from_millis(10));
            }
            if thread.is_finished() {
                join(root.as_str(), thread);
            } else {
                log::warn(format!(
                    "[{root}] работа не закончена и брошена: на диске остаётся прежний индекс"
                ));
            }
        }
    }
}

fn join(root: &str, thread: JoinHandle<()>) {
    if thread.join().is_err() {
        log::error(format!("[{root}] поток папки завершился с ошибкой"));
    }
}

/// Настройки папки, которые подействуют только после перезапуска демона.
fn compare(
    folder: &Folder,
    entry: &PathEntry,
    indexer: &IndexerSection,
    report: &mut ReloadReport,
) {
    let active = &folder.entry;
    let fields = [
        ("language", entry.language != active.language),
        ("debounce_ms", entry.debounce_ms != active.debounce_ms),
        (
            "quick_window_ms",
            entry.quick_window_ms != active.quick_window_ms,
        ),
        ("batch_ms", entry.batch_ms != active.batch_ms),
        (
            "max_code_file_size_bytes",
            entry.max_code_file_size_bytes != active.max_code_file_size_bytes,
        ),
        (
            "bulk_batch_threshold",
            entry.bulk_batch_threshold != active.bulk_batch_threshold,
        ),
        ("[indexer]", *indexer != folder.indexer),
    ];
    let mut changed = Vec::new();
    for (name, is_changed) in fields {
        if is_changed {
            changed.push(name);
        }
    }
    if !changed.is_empty() {
        report.restart_required.push(format!(
            "daemon: {} — перезапустите daemon для применения {}",
            folder.root,
            changed.join(", ")
        ));
    }
}
