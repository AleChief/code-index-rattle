//! Вызов инструмента: проверки уровня сервера, свежий индекс, предел времени, форма ответа.

use crate::answers;
use crate::dedup::{self, Dedup, prints_of};
use crate::diagnostics::{self, Diagnostics};
use crate::fields::{field, get_mut, remove, set, texts};
use crate::peers::Peers;
use crate::repos::{self, Live, Repo, Snapshot, Step, Watch};
use crate::rpc::RpcError;
use crate::schema;
use crate::selector::{self, Selection};
use crate::sets;
use crate::settings::{Peer, Place, Settings};
use ci_base::index::Index;
use ci_config::home;
use ci_daemon::extra::Extra;
use ci_daemon::log;
use ci_json::Json;
use ci_tools::{Limits, Reply, Source, check, is_past, page, remote};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Эти инструменты отвечают за миллисекунды на любой ввод. Опоздавшие им не мешают, а без
/// `health` не узнать, что происходит с сервером.
const LIGHT_TOOLS: [&str; 9] = [
    "get_class",
    "get_file_summary",
    "get_function",
    "get_imports",
    "get_stats",
    "health",
    "list_files",
    "read_file",
    "stat_file",
];
/// Сколько после срока ждать поиск, который по сроку останавливается сам: он проверяет время
/// между файлами и отдаёт найденное.
const LAST_FILE_TIME: Duration = Duration::from_secs(5);
/// Стек потока, который выполняет инструмент.
const STACK: usize = 16 * 1024 * 1024;
/// Столько вызовов, не уложившихся в срок, может ещё выполняться. Прервать поток нельзя,
/// и без предела повторы долгого вызова заняли бы всю машину.
const MOST_LATE: usize = 8;
/// Сколько инструмент git работает сверх срока: к этому времени отказ уже отправлен, и ответ
/// всегда один и тот же.
const GIT_GRACE: Duration = Duration::from_millis(200);
/// Сколько ждать потоки папок при остановке.
const STOP_TIME: Duration = Duration::from_secs(10);
/// Шаг ожидания того, кому между шагами делать нечего.
const LONG_STEP: Duration = Duration::from_secs(3600);

/// Кто выполняет инструмент.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Owner {
    Core,
    Git,
    /// Инструмент языка папки.
    Extra,
}

struct Tool {
    name: &'static str,
    owner: Owner,
    allowed: Option<Vec<String>>,
    needs_repo: bool,
    /// Схема, по которой проверяются аргументы инструмента языка.
    schema: Json,
    listed: Json,
}

/// Перечень инструментов. Зависит от языков папок. Инструменты git видны всегда, как у
/// оригинала: репозиторий без `git = true` отвечает на них, как его включить.
struct Catalog {
    /// По возрастанию имени.
    tools: Vec<Tool>,
    aliases: Vec<String>,
    /// Репозиторий для вызова без `repo`.
    default: Option<String>,
    /// Все инструменты языков: список разрешённых действует только на своих клиентов.
    extras: Vec<&'static str>,
}

/// Репозиторий: свой или на другой машине.
#[derive(Clone)]
pub enum Entry {
    Here(Arc<Repo>),
    There(Arc<Peer>),
}

impl Entry {
    pub fn alias(&self) -> &str {
        match self {
            Entry::Here(repo) => repo.alias.as_str(),
            Entry::There(peer) => peer.alias.as_str(),
        }
    }
}

/// Чем новый список репозиториев отличается от прежнего.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Difference {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub changed: Vec<String>,
    /// Изменился ли перечень инструментов для клиентов.
    pub is_catalog_new: bool,
}

impl Difference {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.changed.is_empty()
    }
}

pub struct Tools {
    pub settings: Settings,
    pub dedup: Dedup,
    watch: Arc<Watch>,
    peers: Peers,
    /// По возрастанию алиаса.
    repos: Mutex<Arc<Vec<Entry>>>,
    /// Языки папок, которых сервер не обслуживает.
    languages: Mutex<Vec<String>>,
    catalog: Mutex<Arc<Catalog>>,
    /// Итог последнего перечитывания настроек; `null` — его не было.
    reloaded: Mutex<Json>,
    threads: Mutex<Vec<JoinHandle<()>>>,
    late: Mutex<usize>,
    /// Растёт в начале и в конце каждой работы.
    steps: AtomicU64,
    /// Ждать ли первое построение без предела: так работает команда `call`.
    is_patient: bool,
}

/// Ответ инструмента для `tools/call`.
#[derive(Debug, Clone)]
pub struct Answer {
    pub text: String,
    pub structured: Option<Json>,
    pub is_error: bool,
}

/// Вызов после проверок.
pub struct Call {
    pub name: String,
    pub owner: Owner,
    pub arguments: Json,
    pub aliases: Vec<String>,
    /// Алиасы набора; `None` — вызов по одному репозиторию или без него.
    pub set: Option<Vec<String>>,
    pub started: Instant,
    /// Пределы ответа и срок, к которому поиск должен остановиться.
    pub limits: Limits,
}

/// Начатый вызов клиента.
pub struct Pending {
    call: Arc<Call>,
    found: Diagnostics,
    session: Option<String>,
    work: Work,
}

type Outcome = Result<Reply, RpcError>;

/// Работа в своём потоке. Прервать поток нельзя: опоздавший дорабатывает, а его ответ
/// выбрасывается.
pub struct Work {
    name: String,
    started: Instant,
    limit: Option<Duration>,
    receiver: Receiver<Outcome>,
    progress: Arc<Mutex<Progress>>,
}

impl Work {
    /// Не уложилась ли работа в срок.
    pub fn is_late(&self) -> bool {
        *lock_of(&self.progress) == Progress::Late
    }
}

/// Чем занят поток вызова.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Progress {
    Running,
    Done,
    /// Ответа уже не ждут.
    Late,
}

/// Фильтры `list_files`: без них с непонятным ключом ответом был бы весь репозиторий.
const FILE_FILTERS: [&str; 6] = [
    "pattern",
    "glob",
    "path_glob",
    "path_prefix",
    "path",
    "language",
];

/// Инструменты, которым нужен досчитанный граф вызовов.
const GRAPH_TOOLS: [&str; 4] = ["get_callers", "get_callees", "find_path", "get_call_tree"];
/// Поиски, у которых неполный ответ говорит, что он неполный.
const GREP_TOOLS: [&str; 2] = ["grep_code", "grep_text"];

fn lock_of<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(error) => error.into_inner(),
    }
}

pub fn failure(text: &str) -> Reply {
    Reply {
        text: text.to_string(),
        is_error: true,
    }
}

pub fn plain(value: &Json) -> Reply {
    Reply {
        text: value.to_text(),
        is_error: false,
    }
}

/// Ответ другой машины без служебных полей: оригинал кладёт в него перечень файлов.
fn without_meta(text: String) -> Reply {
    if text.contains("\"_meta\"") {
        if let Ok(mut value) = Json::parse(text.as_str()) {
            remove(&mut value, "_meta");
            return plain(&value);
        }
    }
    Reply {
        text,
        is_error: false,
    }
}

fn start_thread(repo: &Arc<Repo>) -> Result<JoinHandle<()>, String> {
    match repos::start(repo.clone()) {
        Ok(thread) => Ok(thread),
        Err(error) => Err(format!("поток репозитория {}: {error}", repo.alias)),
    }
}

/// Репозиторий для вызова без `repo`: из настройки, а без неё — единственный.
fn default_alias(aliases: &[String], configured: &Option<String>) -> Option<String> {
    if let Some(alias) = configured {
        if aliases.contains(alias) {
            return Some(alias.clone());
        }
    }
    if aliases.len() == 1 {
        Some(aliases[0].clone())
    } else {
        None
    }
}

fn build_catalog(repos: &[Entry], settings: &Settings, languages: Vec<String>) -> Catalog {
    let mut aliases = Vec::new();
    // Языки других машин неизвестны.
    let mut languages = languages;
    for entry in repos {
        aliases.push(entry.alias().to_string());
        if let Entry::Here(repo) = entry {
            if let Some(language) = repo.live().language {
                languages.push(language);
            }
        }
    }
    let default = default_alias(aliases.as_slice(), &settings.default_repo);
    let mut tools = Vec::new();
    let mut extras = Vec::new();
    for owner in [Owner::Core, Owner::Git, Owner::Extra] {
        let specs = match owner {
            Owner::Core => ci_tools::specs(),
            Owner::Git => ci_git::specs(),
            Owner::Extra => ci_daemon::extra::specs(languages.as_slice()),
        };
        for spec in specs {
            if owner == Owner::Extra {
                extras.push(spec.name);
            }
            if !is_enabled(settings, spec.name) {
                continue;
            }
            let is_mass = is_listed(&settings.mass_mode_tools, spec.name);
            let mut allowed = schema::allowed_params(&spec);
            // Выключенный массовый режим: ключа нет в схеме, и советовать его нельзя.
            if owner == Owner::Extra && !is_mass {
                if let (Some(names), Some(param)) =
                    (allowed.as_mut(), schema::mass_mode_param(spec.name))
                {
                    names.retain(|name| name != param);
                }
            }
            tools.push(Tool {
                name: spec.name,
                owner,
                allowed,
                needs_repo: schema::needs_repo(&spec.input_schema),
                listed: schema::listed(&spec, aliases.as_slice(), default.as_deref(), is_mass),
                schema: spec.input_schema,
            });
        }
    }
    tools.sort_by(|a, b| a.name.cmp(b.name));
    Catalog {
        tools,
        aliases,
        default,
        extras,
    }
}

/// Язык и git папки по настройкам; `root` нужен, чтобы определить незаданный язык.
fn live_of(place: &Place, root: &str) -> Live {
    Live {
        language: ci_daemon::languages::language_of(&place.language, root),
        git: place.git.clone(),
        port: place.port,
    }
}

pub fn is_listed(names: &[String], name: &str) -> bool {
    names.iter().any(|known| known.as_str() == name)
}

pub fn is_enabled(settings: &Settings, name: &str) -> bool {
    settings.allowed_tools.is_empty() || is_listed(&settings.allowed_tools, name)
}

impl Catalog {
    fn find(&self, name: &str) -> Option<&Tool> {
        self.tools.iter().find(|tool| tool.name == name)
    }
}

impl Tools {
    /// Открывает репозитории. Папки из `--path` читаются сразу, остальные — при первом вызове.
    pub fn open(places: &[Place], settings: Settings, is_patient: bool) -> Result<Tools, String> {
        let watch = Arc::new(Watch::new());
        let mut list = Vec::new();
        for place in places {
            list.push(match &place.peer {
                Some(peer) => Entry::There(Arc::new(peer.clone())),
                None => Entry::Here(Arc::new(Repo::new(place, watch.clone()))),
            });
        }
        let mut threads = Vec::new();
        for (entry, place) in list.iter().zip(places) {
            let Entry::Here(repo) = entry else {
                continue;
            };
            threads.push(start_thread(repo)?);
            if place.is_named {
                repo.warm();
            }
        }
        let languages = settings.languages.clone();
        let catalog = build_catalog(list.as_slice(), &settings, languages.clone());
        Ok(Tools {
            dedup: Dedup::new(settings.dedup_enabled, dedup::STANDARD),
            settings,
            watch,
            peers: Peers::new(),
            repos: Mutex::new(Arc::new(list)),
            languages: Mutex::new(languages),
            catalog: Mutex::new(Arc::new(catalog)),
            reloaded: Mutex::new(Json::Null),
            threads: Mutex::new(threads),
            late: Mutex::new(0),
            steps: AtomicU64::new(0),
            is_patient,
        })
    }

    /// Не изменилось — вызовов с прошлого раза не было.
    pub fn steps(&self) -> u64 {
        self.steps.load(Ordering::Relaxed)
    }

    pub fn repos(&self) -> Arc<Vec<Entry>> {
        lock_of(&self.repos).clone()
    }

    pub fn watch(&self) -> &Watch {
        &self.watch
    }

    pub fn peers(&self) -> &Peers {
        &self.peers
    }

    pub fn is_patient(&self) -> bool {
        self.is_patient
    }

    /// Сколько ждать ответа инструмента. `is_set` — он ищет по набору репозиториев.
    pub fn wait_time(&self, name: &str, is_set: bool) -> Option<Duration> {
        let limit = self.tool_time()?;
        if is_set || GREP_TOOLS.contains(&name) {
            Some(limit.saturating_add(LAST_FILE_TIME))
        } else {
            Some(limit)
        }
    }

    /// Когда кончается срок вызова, начатого в `started`.
    pub fn tool_end(&self, started: Instant) -> Option<Instant> {
        started.checked_add(self.tool_time()?)
    }

    /// Срок одного вызова.
    pub fn tool_time(&self) -> Option<Duration> {
        if self.is_patient {
            None
        } else {
            self.settings.tool_timeout
        }
    }

    pub fn reloaded(&self) -> Json {
        lock_of(&self.reloaded).clone()
    }

    pub fn set_reloaded(&self, result: Json) {
        *lock_of(&self.reloaded) = result;
    }

    fn catalog(&self) -> Arc<Catalog> {
        lock_of(&self.catalog).clone()
    }

    pub fn aliases(&self) -> Vec<String> {
        self.catalog().aliases.clone()
    }

    /// Чей это инструмент языка; для запросов с других машин.
    pub fn has_extra(&self, name: &str) -> bool {
        self.catalog().extras.contains(&name)
    }

    pub fn find(&self, alias: &str) -> Option<Entry> {
        for entry in self.repos().iter() {
            if entry.alias() == alias {
                return Some(entry.clone());
            }
        }
        None
    }

    /// Применяет языки и настройки git из перечитанного `daemon.toml`. Список репозиториев
    /// остаётся прежним. `true` — изменился перечень инструментов.
    pub fn apply(&self, places: &[Place]) -> bool {
        let repos = self.repos();
        for entry in repos.iter() {
            let Entry::Here(repo) = entry else {
                continue;
            };
            let mut live = Live {
                language: repo.live().language,
                ..Live::default()
            };
            for place in places {
                if place.alias == repo.alias {
                    live = live_of(place, repo.root.as_str());
                }
            }
            repo.set_live(live);
        }
        self.renew_catalog(repos.as_slice())
    }

    /// `true` — перечень изменился.
    fn renew_catalog(&self, repos: &[Entry]) -> bool {
        let catalog = build_catalog(repos, &self.settings, lock_of(&self.languages).clone());
        let mut held = lock_of(&self.catalog);
        let is_same = catalog.tools.len() == held.tools.len()
            && catalog
                .tools
                .iter()
                .zip(&held.tools)
                .all(|(new, old)| new.listed == old.listed);
        *held = Arc::new(catalog);
        !is_same
    }

    /// Меняет список репозиториев. Прежние папки остаются со своими индексами. При ошибке
    /// не меняется ничего. Уже начатые вызовы дорабатывают со старым списком.
    /// `languages` — языки всех папок `daemon.toml`.
    pub fn replace(&self, places: &[Place], languages: Vec<String>) -> Result<Difference, String> {
        let old = self.repos();
        let mut out = Difference::default();
        let mut list = Vec::new();
        // Папки, которые остаются, и их новые настройки.
        let mut kept: Vec<(Arc<Repo>, Live)> = Vec::new();
        let mut fresh: Vec<Arc<Repo>> = Vec::new();
        for place in places {
            let known = old
                .iter()
                .find(|entry| entry.alias() == place.alias.as_str());
            let root = home::canonical(place.dir.as_str());
            let is_same = match (&place.peer, known) {
                (Some(peer), Some(Entry::There(old))) => peer == &**old,
                (None, Some(Entry::Here(repo))) if repo.root == root => {
                    let live = live_of(place, root.as_str());
                    let is_same = repo.live() == live;
                    kept.push((repo.clone(), live));
                    list.push(Entry::Here(repo.clone()));
                    if !is_same {
                        out.changed.push(place.alias.clone());
                    }
                    continue;
                }
                _ => false,
            };
            if known.is_none() {
                out.added.push(place.alias.clone());
            } else if !is_same {
                out.changed.push(place.alias.clone());
            }
            if let Some(peer) = &place.peer {
                list.push(Entry::There(Arc::new(peer.clone())));
                continue;
            }
            if !std::path::Path::new(root.as_str()).is_dir() {
                return Err(format!(
                    "Корень локального репо '{}' не существует или не является каталогом: {root}",
                    place.alias
                ));
            }
            let repo = Arc::new(Repo::new(place, self.watch.clone()));
            fresh.push(repo.clone());
            list.push(Entry::Here(repo));
        }
        for entry in old.iter() {
            if !places.iter().any(|place| place.alias == entry.alias()) {
                out.removed.push(entry.alias().to_string());
            }
        }
        self.start_threads(fresh.as_slice())?;
        for (repo, live) in kept {
            repo.set_live(live);
        }
        *lock_of(&self.repos) = Arc::new(list.clone());
        *lock_of(&self.languages) = languages;
        out.is_catalog_new = self.renew_catalog(list.as_slice());
        for entry in old.iter() {
            if let Entry::Here(repo) = entry {
                let is_kept = list
                    .iter()
                    .any(|entry| matches!(entry, Entry::Here(other) if Arc::ptr_eq(other, repo)));
                if !is_kept {
                    repo.stop();
                }
            }
        }
        Ok(out)
    }

    fn start_threads(&self, fresh: &[Arc<Repo>]) -> Result<(), String> {
        let mut started = Vec::new();
        for repo in fresh {
            match start_thread(repo) {
                Ok(thread) => started.push(thread),
                Err(error) => {
                    for repo in fresh {
                        repo.stop();
                    }
                    return Err(error);
                }
            }
        }
        let mut threads = lock_of(&self.threads);
        threads.retain(|thread| !thread.is_finished());
        threads.append(&mut started);
        Ok(())
    }

    /// Массив `tools` ответа `tools/list`.
    pub fn list(&self) -> Json {
        let mut items = Vec::new();
        for tool in &self.catalog().tools {
            items.push(tool.listed.clone());
        }
        Json::Array(items)
    }

    /// Дописывает индексы и отпускает блокировки. Большое построение не ждёт до конца:
    /// файлы заменяются целиком, и оборванная работа их не портит.
    pub fn finish(&self) {
        for entry in self.repos().iter() {
            if let Entry::Here(repo) = entry {
                repo.stop();
            }
        }
        let started = Instant::now();
        for thread in std::mem::take(&mut *lock_of(&self.threads)) {
            while !thread.is_finished() && started.elapsed() < STOP_TIME {
                std::thread::sleep(Duration::from_millis(10));
            }
            if thread.is_finished() {
                let _ = thread.join();
            }
        }
    }

    /// Вызов инструмента. `session` — сессия, в которой отсеиваются повторы.
    pub fn call(
        self: &Arc<Tools>,
        name: &str,
        arguments: Option<&Json>,
        session: Option<&str>,
    ) -> Result<Answer, RpcError> {
        let pending = self.start(name, arguments, session)?;
        loop {
            if let Some(outcome) = self.wait(&pending, LONG_STEP) {
                return outcome;
            }
        }
    }

    /// Проверяет вызов и начинает его в отдельном потоке. Ответ отдаёт `wait`.
    pub fn start(
        self: &Arc<Tools>,
        name: &str,
        arguments: Option<&Json>,
        session: Option<&str>,
    ) -> Result<Pending, RpcError> {
        let catalog = self.catalog();
        let tool = catalog.find(name);
        let arguments = own_arguments(tool, name, arguments);
        let found = match tool {
            Some(tool) => diagnostics::inspect(name, tool.allowed.as_ref(), Some(&arguments)),
            None => Diagnostics::default(),
        };
        self.check_access(name, &arguments)?;
        if let Err(message) = check_values(tool, name, &arguments, &found) {
            let mut call = self.new_call(&catalog, name, Owner::Core, arguments);
            call.aliases.clear();
            return Ok(Pending {
                call: Arc::new(call),
                found,
                session: None,
                work: refused(name, message.as_str()),
            });
        }
        let call = Arc::new(self.check(&catalog, tool, name, arguments, &found)?);
        let own = call.clone();
        let limit = self.wait_time(name, call.set.is_some());
        let work = self.launch(name, limit, move |tools| tools.execute(&own));
        Ok(Pending {
            call,
            found,
            session: session.map(str::to_string),
            work,
        })
    }

    /// Начинает работу в своём потоке. Если опоздавших слишком много, ответом сразу будет
    /// отказ.
    pub fn launch<F>(self: &Arc<Tools>, name: &str, limit: Option<Duration>, job: F) -> Work
    where
        F: FnOnce(&Arc<Tools>) -> Outcome + Send + 'static,
    {
        let (sender, receiver) = mpsc::channel();
        let progress = Arc::new(Mutex::new(Progress::Running));
        let work = Work {
            name: name.to_string(),
            started: Instant::now(),
            limit,
            receiver,
            progress: progress.clone(),
        };
        if !LIGHT_TOOLS.contains(&name) && *lock_of(&self.late) >= MOST_LATE {
            let _ = sender.send(Ok(failure(&format!(
                "сервер ещё выполняет {MOST_LATE} вызовов, прерванных по `[mcp].tool_timeout_sec`; \
                 повторите запрос позже"
            ))));
            return work;
        }
        let tools = self.clone();
        let spare = sender.clone();
        let spawned = std::thread::Builder::new()
            .name(format!("tool {name}"))
            .stack_size(STACK)
            .spawn(move || {
                tools.steps.fetch_add(1, Ordering::Relaxed);
                let _ = sender.send(job(&tools));
                tools.steps.fetch_add(1, Ordering::Relaxed);
                let mut progress = lock_of(&progress);
                if *progress == Progress::Late {
                    *lock_of(&tools.late) -= 1;
                }
                *progress = Progress::Done;
            });
        if let Err(error) = spawned {
            let _ = spare.send(Ok(failure(&format!(
                "поток для инструмента не создан: {error}"
            ))));
        }
        work
    }

    /// Ждёт ответ клиенту не дольше `step`; `None` — ещё не готов.
    pub fn wait(&self, pending: &Pending, step: Duration) -> Option<Result<Answer, RpcError>> {
        Some(match self.wait_work(&pending.work, step)? {
            Ok(reply) => self.shape(
                &pending.call,
                reply,
                &pending.found,
                pending.session.as_deref(),
            ),
            Err(error) => Err(error),
        })
    }

    /// То же для самой работы.
    pub fn wait_work(&self, work: &Work, step: Duration) -> Option<Outcome> {
        let left = match work.limit {
            Some(limit) => limit.saturating_sub(work.started.elapsed()),
            None => step,
        };
        Some(match work.receiver.recv_timeout(left.min(step)) {
            Ok(outcome) => outcome,
            Err(RecvTimeoutError::Disconnected) => Ok(failure("инструмент не ответил")),
            Err(RecvTimeoutError::Timeout) if left > step || work.limit.is_none() => {
                return None;
            }
            Err(RecvTimeoutError::Timeout) => self.give_up(work),
        })
    }

    /// Больше не ждёт ответа.
    pub fn give_up(&self, work: &Work) -> Outcome {
        let mut progress = lock_of(&work.progress);
        if *progress == Progress::Done {
            // Ответ пришёл в последний момент.
            if let Ok(outcome) = work.receiver.try_recv() {
                return outcome;
            }
        }
        if *progress == Progress::Running {
            *progress = Progress::Late;
            *lock_of(&self.late) += 1;
        }
        let mut seconds = work.started.elapsed().as_secs();
        if let Some(limit) = self.settings.tool_timeout {
            seconds = seconds.min(limit.as_secs());
        }
        log::warn(format!(
            "вызов инструмента {} не уложился в {seconds} с: ответ отброшен, поток дорабатывает",
            work.name
        ));
        Ok(failure(&format!(
            "вызов не уложился в {seconds} с и прерван; предел — `[mcp].tool_timeout_sec` в \
             daemon.toml; повторите запрос уже, например с `path_glob`"
        )))
    }

    /// Разрешён ли инструмент и его массовый режим.
    fn check_access(&self, name: &str, arguments: &Json) -> Result<(), RpcError> {
        if !is_enabled(&self.settings, name) {
            return Err(RpcError::invalid_params(format!(
                "tool '{name}' is disabled by [tools].enabled whitelist in daemon.toml"
            )));
        }
        if !is_listed(&self.settings.mass_mode_tools, name) {
            check_mass(name, arguments)?;
        }
        Ok(())
    }

    fn new_call(&self, catalog: &Catalog, name: &str, owner: Owner, arguments: Json) -> Call {
        let started = Instant::now();
        Call {
            name: name.to_string(),
            owner,
            arguments,
            aliases: catalog.aliases.clone(),
            set: None,
            started,
            limits: self.settings.limits.until(self.tool_end(started)),
        }
    }

    /// Порядок проверок — как в `call_tool` оригинала: от него зависит, какая
    /// ошибка придёт на вызов с несколькими.
    fn check(
        &self,
        catalog: &Catalog,
        tool: Option<&Tool>,
        name: &str,
        mut arguments: Json,
        found: &Diagnostics,
    ) -> Result<Call, RpcError> {
        let refuse = |message: String| Err(RpcError::invalid_params(message));
        check_params(name, &arguments, found)?;
        let aliases = catalog.aliases.as_slice();
        // У этой машины может не быть папок 1С, но искать объект по соседним она всё равно умеет.
        let is_searchable = schema::is_multi_repo(name);
        let mut needs_repo = match tool {
            Some(tool) => tool.needs_repo,
            None => is_searchable,
        };
        let mut set_aliases = None;
        if is_searchable {
            let selection = match selector::select(&arguments, aliases) {
                Ok(selection) => selection,
                Err(message) => return refuse(message),
            };
            if let Selection::Many(chosen) = &selection {
                if page::requested_offset(&arguments) > 0 {
                    return refuse(
                        "offset не применяется к набору репозиториев: у каждого своё \
                         продолжение. Возьмите next_call нужной группы (в её page или рядом \
                         с repo) или передайте один repo"
                            .to_string(),
                    );
                }
                if let Err(message) = selector::check_limits(name, &arguments) {
                    return refuse(message);
                }
                needs_repo = false;
                set_aliases = Some(chosen.clone());
            }
            selector::apply(&mut arguments, selection);
        }
        if needs_repo && !has_repo(&arguments) {
            match &catalog.default {
                Some(alias) => set(&mut arguments, "repo", Json::text(alias.as_str())),
                None => {
                    return refuse(format!(
                        "не передан параметр 'repo'. Доступные: {}. Укажите один из них либо \
                         задайте [mcp].default_repo в daemon.toml",
                        schema::format_repo_list(aliases)
                    ));
                }
            }
        }
        let owner = match tool {
            Some(tool) => tool.owner,
            None if is_searchable => Owner::Extra,
            None => return refuse("tool not found".to_string()),
        };
        if owner == Owner::Extra && set_aliases.is_none() {
            check_extra_repo(&arguments, aliases)?;
        }
        let mut call = self.new_call(catalog, name, owner, arguments);
        call.set = set_aliases;
        Ok(call)
    }

    fn execute(self: &Arc<Tools>, call: &Call) -> Result<Reply, RpcError> {
        if let Some(aliases) = &call.set {
            return sets::search(self, call, aliases);
        }
        match call.name.as_str() {
            "health" => Ok(match brief(call) {
                Ok(brief) => plain(&answers::health(self, brief)),
                Err(reply) => reply,
            }),
            "get_stats" => Ok(self.stats(call)),
            _ => Ok(self.single(call)),
        }
    }

    fn stats(self: &Arc<Tools>, call: &Call) -> Reply {
        // Аргументы проверяет `ci_tools`: пустой набор отвечает, не считая.
        let reply = ci_tools::call_sources(
            &[],
            call.name.as_str(),
            &without_repo(&call.arguments),
            &call.limits,
        );
        if reply.is_error {
            return reply;
        }
        match call.arguments.get("repo") {
            None | Some(Json::Null) => plain(&answers::all_stats(self)),
            Some(Json::String(alias)) => match self.find(alias.as_str()) {
                Some(Entry::Here(repo)) => plain(&answers::stats(self, &repo)),
                Some(Entry::There(peer)) => plain(&self.peers.stats(&peer)),
                None => self.unknown_repo(call),
            },
            Some(_) => {
                ci_tools::call_sources(&[], call.name.as_str(), &call.arguments, &call.limits)
            }
        }
    }

    /// Свежий снимок репозитория или ответ вместо него.
    pub fn ask(&self, repo: &Repo, step: Step, started: Instant) -> Result<Snapshot, Json> {
        let mut wait = self.settings.batch_wait;
        if let Some(limit) = self.settings.tool_timeout {
            // Ожидание не должно съесть всё время вызова.
            wait = wait.min(limit.saturating_sub(started.elapsed()));
        }
        repo.ask(step, wait, self.is_patient)
    }

    /// Вызов по одному репозиторию.
    pub fn single(&self, call: &Call) -> Reply {
        let name = call.name.as_str();
        if call.owner == Owner::Git {
            if let Some(reply) = ci_git::check_args(name, &call.arguments) {
                return reply;
            }
        }
        let alias = match call.arguments.get("repo") {
            Some(Json::String(alias)) => alias.as_str(),
            // Инструмент сам объяснит, что не так с аргументами.
            _ => return self.without_index(call),
        };
        let repo = match self.find(alias) {
            Some(Entry::Here(repo)) => repo,
            Some(Entry::There(peer)) => return self.elsewhere(call, &peer),
            None => {
                let unknown = self.unknown_repo(call);
                return match call.owner {
                    Owner::Git => unknown,
                    _ => self.after_check(call, unknown),
                };
            }
        };
        if call.owner == Owner::Git {
            return self.git(call, &repo);
        }
        // Данных 1С у другого языка не будет, и ждать их незачем.
        if call.owner == Owner::Extra
            && let Some(answer) = answers::other_language(&repo, name)
        {
            return plain(&answer);
        }
        let step = if call.owner == Owner::Extra || GRAPH_TOOLS.contains(&name) {
            Step::Full
        } else {
            Step::Text
        };
        let snapshot = match self.ask(&repo, step, call.started) {
            Ok(snapshot) => snapshot,
            Err(answer) => return self.after_check(call, plain(&answer)),
        };
        if call.owner == Owner::Extra {
            let reply =
                snapshot
                    .extra
                    .call(alias, &snapshot.index, name, &call.arguments, &call.limits);
            return match reply {
                Some(reply) => reply,
                None => plain(&Json::Object(vec![field(
                    "error",
                    Json::String(format!(
                        "инструмент {name} есть только у репозиториев 1С, а '{alias}' — другой"
                    )),
                )])),
            };
        }
        let live = repo.live();
        match names_of(call) {
            Ok(None) => {}
            Ok(Some(names)) => return self.mass(call, names.as_slice(), alias, &snapshot, &live),
            Err(message) => return failure(message.as_str()),
        }
        self.core(call, alias, &snapshot, &live, &call.arguments)
    }

    /// Репозиторий на другой машине: вызов выполняет её сервер.
    fn elsewhere(&self, call: &Call, peer: &Peer) -> Reply {
        let name = call.name.as_str();
        if call.owner == Owner::Git {
            return without_meta(self.peers.ask(peer, name, &call.arguments));
        }
        if call.owner == Owner::Extra {
            let params = Json::Object(vec![
                field("tool_name", Json::text(name)),
                field("args", call.arguments.clone()),
            ]);
            let text = self.peers.ask(peer, "extension", &params);
            return match Json::parse(text.as_str()) {
                Ok(mut value) => {
                    remove(&mut value, "_meta");
                    plain(&value)
                }
                Err(_) => plain(&Json::Object(vec![field("raw", Json::String(text))])),
            };
        }
        if let Err(message) = names_of(call) {
            return failure(message.as_str());
        }
        let forwarded = match remote::forward(name, &call.arguments) {
            Ok(forwarded) => forwarded,
            Err(reply) => return reply,
        };
        let text = self.peers.ask(peer, name, &forwarded.args);
        if !schema::is_multi_repo(name) {
            return without_meta(text);
        }
        plain(&match Json::parse(text.as_str()) {
            Ok(mut value) => {
                remove(&mut value, "_meta");
                forwarded.explain(&mut value);
                value
            }
            Err(_) => Json::Object(vec![field("error", Json::text("invalid search response"))]),
        })
    }

    fn core(
        &self,
        call: &Call,
        alias: &str,
        snapshot: &Snapshot,
        live: &Live,
        arguments: &Json,
    ) -> Reply {
        let bound = snapshot.extra.bindings(alias, &snapshot.index);
        let source = Source {
            alias,
            index: &snapshot.index,
            bindings: bound.get(),
            language: live.language.as_deref(),
        };
        ci_tools::call_sources(&[source], call.name.as_str(), arguments, &call.limits)
    }

    /// Неверные аргументы важнее неготовой папки и незнакомого репозитория.
    fn after_check(&self, call: &Call, reply: Reply) -> Reply {
        let checked = self.without_index(call);
        if checked.is_error { checked } else { reply }
    }

    /// Вызов над пустым индексом: проверяет одни аргументы.
    fn without_index(&self, call: &Call) -> Reply {
        let alias = match call.arguments.get("repo") {
            Some(Json::String(alias)) => alias.as_str(),
            _ => "",
        };
        if call.owner != Owner::Core {
            return Reply {
                text: String::new(),
                is_error: false,
            };
        }
        let snapshot = Snapshot {
            index: Arc::new(Index::default()),
            extra: Arc::new(Extra::empty()),
        };
        let mut arguments = call.arguments.clone();
        match names_of(call) {
            Ok(None) => {}
            Ok(Some(_)) => {
                remove(&mut arguments, "names");
            }
            Err(message) => return failure(message.as_str()),
        }
        let live = Live::default();
        self.core(call, alias, &snapshot, &live, &arguments)
    }

    /// Массовый режим: каждое имя — как отдельный вызов, ответы в порядке запроса.
    fn mass(
        &self,
        call: &Call,
        names: &[String],
        alias: &str,
        snapshot: &Snapshot,
        live: &Live,
    ) -> Reply {
        let mut own = call.arguments.clone();
        remove(&mut own, "names");
        let mut results = Vec::new();
        for name in names {
            if is_past(call.limits.deadline) {
                return failure("массовый вызов прерван по сроку");
            }
            set(&mut own, "name", Json::text(name.as_str()));
            let reply = self.core(call, alias, snapshot, live, &own);
            if reply.is_error {
                return reply;
            }
            let result = match Json::parse(reply.text.as_str()) {
                Ok(mut value) => {
                    remove(&mut value, "_meta");
                    value
                }
                Err(_) => Json::Object(vec![field("error", Json::String(reply.text))]),
            };
            results.push(result);
        }
        if names.is_empty() {
            // Остальные аргументы проверяются и при пустом списке.
            set(&mut own, "name", Json::text(""));
            let reply = self.core(call, alias, snapshot, live, &own);
            if reply.is_error {
                return reply;
            }
        }
        plain(&Json::Object(vec![field("results", Json::Array(results))]))
    }

    /// git отвечает и по папке, индекс которой ещё не готов: он читает `.git`.
    fn git(&self, call: &Call, repo: &Repo) -> Reply {
        let live = repo.live();
        let alias = repo.alias.as_str();
        if !live.git.is_enabled {
            return ci_git::disabled(alias);
        }
        let snapshot = match self.ask(repo, Step::Text, call.started) {
            Ok(snapshot) => snapshot,
            Err(_) => match repo.last() {
                Some(snapshot) => snapshot,
                None => Snapshot {
                    index: Arc::new(Index::build(repo.root.clone(), Vec::new())),
                    extra: Arc::new(Extra::empty()),
                },
            },
        };
        let bound = snapshot.extra.bindings(alias, &snapshot.index);
        let git = ci_git::GitRepo {
            alias,
            index: &snapshot.index,
            git_path: live.git.path.as_deref(),
            language: live.language.as_deref().unwrap_or(""),
            bindings: bound.get(),
            modules: snapshot.extra.modules(),
        };
        let name = call.name.as_str();
        // Поток, чей ответ уже не ждут, занимает место среди опоздавших. Снаружи его не
        // остановить, поэтому git сам заканчивает работу, когда срок вышел.
        let until = match call.limits.deadline {
            Some(end) => end.checked_add(GIT_GRACE),
            None => None,
        };
        match ci_git::call_until(&git, name, &call.arguments, &call.limits, until) {
            Some(reply) => reply,
            None => failure(&format!("инструмент {name} не выполнен")),
        }
    }

    fn unknown_repo(&self, call: &Call) -> Reply {
        let alias = match call.arguments.get("repo") {
            Some(Json::String(alias)) => alias.as_str(),
            _ => "",
        };
        plain(&answers::unknown_repo(alias, call.aliases.as_slice()))
    }

    fn shape(
        &self,
        call: &Call,
        reply: Reply,
        found: &Diagnostics,
        session: Option<&str>,
    ) -> Result<Answer, RpcError> {
        if reply.is_error {
            return Ok(shape_error(reply, found));
        }
        let mut found = found.clone();
        found.language = self.unknown_language(call);
        // Служебные ответы и отказ «неизвестный repo» оригинал отдаёт одним текстом.
        let name = call.name.as_str();
        let is_plain = name == "health" || name == "get_stats" || !has_known_repo(call);
        let as_is = |text: String| Answer {
            text,
            structured: None,
            is_error: false,
        };
        let offset = page::requested_offset(&call.arguments);
        if is_plain && found.is_empty() && offset == 0 {
            return Ok(as_is(reply.text));
        }
        let mut payload = match Json::parse(reply.text.as_str()) {
            Ok(payload) => payload,
            Err(_) => return Ok(as_is(reply.text)),
        };
        let known = without_unknown(&call.arguments, &found);
        let is_paged = page::finish(&mut payload, name, &known, self.is_elsewhere(call));
        found.annotate(&mut payload);
        let is_forwarded = self.is_forwarded_text(call);
        // Текст другой машины остаётся как есть: порядок ключей выбрала она.
        if !is_forwarded || is_paged || !found.is_empty() {
            payload.sort_keys();
        }
        if call.set.is_some() {
            self.deliver_set(call, &known, &mut payload, session)?;
        } else if offset == 0 {
            // Продолжение списка отдаётся целиком: из страницы строки не убираем.
            let scope = delivery_scope(name, &call.arguments);
            self.dedup.process(session, scope.as_str(), &mut payload);
        }
        let text = payload.to_text();
        let structured = if is_plain || is_forwarded {
            None
        } else {
            Some(payload)
        };
        Ok(Answer {
            text,
            structured,
            is_error: false,
        })
    }

    /// Ответ другой машины на обычный инструмент: оригинал отдаёт его одним текстом.
    fn is_forwarded_text(&self, call: &Call) -> bool {
        let name = call.name.as_str();
        call.owner != Owner::Extra && !schema::is_multi_repo(name) && self.is_elsewhere(call)
    }

    /// Лежит ли репозиторий вызова на другой машине.
    fn is_elsewhere(&self, call: &Call) -> bool {
        match call.arguments.get("repo").and_then(Json::as_str) {
            Some(alias) => matches!(self.find(alias), Some(Entry::There(_))),
            None => false,
        }
    }

    /// Каких файлов вместо запрошенного языка полон репозиторий. `None` — язык в нём есть
    /// либо не задан.
    fn unknown_language(&self, call: &Call) -> Option<String> {
        let language = call.arguments.get("language").and_then(Json::as_str)?;
        let alias = call.arguments.get("repo").and_then(Json::as_str)?;
        let Some(Entry::Here(repo)) = self.find(alias) else {
            return None;
        };
        if language.is_empty() {
            return None;
        }
        let snapshot = repo.last()?;
        let mut known: Vec<&str> = Vec::new();
        for file in &snapshot.index.files {
            if file.language == language {
                return None;
            }
            if !known.contains(&file.language.as_str()) {
                known.push(file.language.as_str());
            }
        }
        if known.is_empty() {
            return None;
        }
        known.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
        Some(format!(
            "Файлов на языке '{language}' в индексе этого репозитория нет. Есть: {}.",
            known.join(", ")
        ))
    }

    /// Отсев повторов и предел размера у ответа набора. Отданными считаются только группы,
    /// которые в ответе остались.
    fn deliver_set(
        &self,
        call: &Call,
        known: &Json,
        payload: &mut Json,
        session: Option<&str>,
    ) -> Result<(), RpcError> {
        let name = call.name.as_str();
        let mut prints = Vec::new();
        for group in groups_of(payload) {
            let scope = scope_of(name, group);
            prints.push(match get_mut(group, "payload") {
                Some(single) => prints_of(scope.as_str(), single),
                None => Vec::new(),
            });
        }
        let mut delivery = self.dedup.begin(session);
        for (group, prints) in groups_of(payload).iter_mut().zip(prints) {
            let scope = scope_of(name, group);
            if let Some(single) = get_mut(group, "payload") {
                delivery.process(scope.as_str(), prints.as_slice(), single);
            }
        }
        let bytes = budget(&call.limits, &call.arguments);
        if let Err(message) = ci_tools::fit_many(payload, name, known, bytes) {
            return Err(RpcError::invalid_params(message));
        }
        let mut delivered = Vec::new();
        for group in groups_of(payload) {
            if group.get("payload").is_some() {
                delivered.push(scope_of(name, group));
            }
        }
        delivery.commit(delivered.as_slice());
        Ok(())
    }
}

/// `brief` из аргументов `health`; ошибку в них называет `ci_tools`.
fn brief(call: &Call) -> Result<bool, Reply> {
    let reply = ci_tools::call_sources(&[], "health", &call.arguments, &Limits::standard());
    if reply.is_error {
        return Err(reply);
    }
    Ok(call.arguments.get("brief") == Some(&Json::Bool(true)))
}

/// Имена массового режима; `None` — их нет. Ошибки — слово в слово как у `serde`.
fn names_of(call: &Call) -> Result<Option<Vec<String>>, String> {
    let given = match call.name.as_str() {
        "get_function" | "get_class" => call.arguments.get("names"),
        _ => None,
    };
    let given = match given {
        None | Some(Json::Null) => return Ok(None),
        Some(given) => given,
    };
    let wrong = |value: &Json, expected: &str| {
        let found = match value {
            Json::Null => "null".to_string(),
            Json::Bool(value) => format!("boolean `{value}`"),
            Json::Int(value) => format!("integer `{value}`"),
            Json::Float(value) => format!("floating point `{value}`"),
            Json::String(value) => format!("string {value:?}"),
            Json::Array(_) => "sequence".to_string(),
            Json::Object(_) => "map".to_string(),
        };
        Err(format!(
            "failed to deserialize parameters: invalid type: {found}, expected {expected}"
        ))
    };
    let Json::Array(items) = given else {
        return wrong(given, "a sequence");
    };
    let mut names = Vec::new();
    for item in items {
        match item {
            Json::String(name) => names.push(name.clone()),
            other => return wrong(other, "a string"),
        }
    }
    Ok(Some(names))
}

fn without_repo(arguments: &Json) -> Json {
    let mut out = arguments.clone();
    remove(&mut out, "repo");
    out
}

fn groups_of(payload: &mut Json) -> &mut [Json] {
    if let Some(result) = get_mut(payload, "result") {
        if let Some(Json::Array(groups)) = get_mut(result, "repos") {
            return groups.as_mut_slice();
        }
    }
    &mut []
}

fn scope_of(tool: &str, group: &Json) -> String {
    let repo = group.get("repo").and_then(Json::as_str).unwrap_or("");
    format!("{tool}|{repo}")
}

/// Репозиторий, которого нет у вызова инструмента языка, — ошибка протокола.
fn check_extra_repo(arguments: &Json, aliases: &[String]) -> Result<(), RpcError> {
    let Some(alias) = arguments.get("repo").and_then(Json::as_str) else {
        return Err(RpcError::invalid_params(format!(
            "не передан параметр 'repo'. Доступные: {}. Укажите один из них либо задайте \
             [mcp].default_repo в daemon.toml",
            schema::format_repo_list(aliases)
        )));
    };
    if is_listed(aliases, alias) {
        return Ok(());
    }
    Err(RpcError::invalid_params(format!(
        "unknown repo '{alias}'. Available: {aliases:?}"
    )))
}

fn has_known_repo(call: &Call) -> bool {
    match call.arguments.get("repo") {
        Some(Json::String(name)) => call.aliases.contains(name),
        _ => true,
    }
}

/// Предел ответа набора в байтах.
fn budget(limits: &Limits, arguments: &Json) -> usize {
    let asked = match arguments.get("max_response_bytes") {
        Some(Json::Int(asked)) => usize::try_from(*asked).ok(),
        _ => None,
    };
    match limits.for_request(asked) {
        0 => Limits::standard().response_bytes,
        bytes => bytes,
    }
}

fn is_blank(value: Option<&Json>) -> bool {
    match value {
        None | Some(Json::Null) => true,
        Some(Json::String(text)) => text.trim().is_empty(),
        Some(_) => false,
    }
}

/// `null` и пустая строка — то же, что непереданный `repo`.
fn has_repo(arguments: &Json) -> bool {
    match arguments.get("repo") {
        None | Some(Json::Null) => false,
        Some(Json::String(text)) => !text.is_empty(),
        Some(_) => true,
    }
}

/// Аргументы под именами, которые знает инструмент.
fn own_arguments(tool: Option<&Tool>, name: &str, arguments: Option<&Json>) -> Json {
    let mut out = match arguments {
        Some(arguments) => arguments.clone(),
        None => Json::Object(Vec::new()),
    };
    check::normalize(&mut out);
    if let Some(tool) = tool
        && tool.owner == Owner::Extra
    {
        ci_daemon::extra::adopt_object_name(name, &tool.schema, &mut out);
    }
    out
}

/// Неверное значение — ошибка, а не пустой ответ.
fn check_values(
    tool: Option<&Tool>,
    name: &str,
    arguments: &Json,
    found: &Diagnostics,
) -> Result<(), String> {
    match tool {
        Some(tool) if tool.owner == Owner::Extra => check::schema(&tool.schema, arguments)?,
        _ => check::core(name, arguments)?,
    }
    check::negative(arguments, found.unknown.as_slice())
}

/// Готовый отказ вместо работы.
fn refused(name: &str, message: &str) -> Work {
    let (sender, receiver) = mpsc::channel();
    let text = Json::Object(vec![field("error", Json::text(message))]).to_text();
    let _ = sender.send(Ok(failure(text.as_str())));
    Work {
        name: name.to_string(),
        started: Instant::now(),
        limit: None,
        receiver,
        progress: Arc::new(Mutex::new(Progress::Done)),
    }
}

/// Область отсева повторов для ответа одного репозитория. Строки `bsl_sql` без запроса ничего
/// не значат: `[1]` от двух разных `COUNT(*)` — два разных факта. Поэтому запрос и параметры
/// входят в область; `limit` и `offset` не входят: это тот же запрос.
fn delivery_scope(tool: &str, arguments: &Json) -> String {
    let alias = arguments.get("repo").and_then(Json::as_str);
    let mut scope = format!("{tool}|{}", alias.unwrap_or(""));
    if tool == "bsl_sql" {
        let mut query = Vec::new();
        for name in ["sql", "params", "normalize_object_literals"] {
            query.push(arguments.get(name).cloned().unwrap_or(Json::Null));
        }
        scope.push('|');
        scope.push_str(Json::Array(query).to_text().as_str());
    }
    scope
}

fn shape_error(reply: Reply, found: &Diagnostics) -> Answer {
    if let Some((text, data)) = found.explain(reply.text.as_str()) {
        return Answer {
            text,
            structured: Some(data),
            is_error: true,
        };
    }
    let structured = match Json::parse(reply.text.as_str()) {
        Ok(data) if data.get("error").is_some() => Some(data),
        _ => None,
    };
    Answer {
        text: reply.text,
        structured,
        is_error: true,
    }
}

/// Аргументы вызова без ключей, которых инструмент не знает: из них собирается вызов
/// следующей страницы.
fn without_unknown(arguments: &Json, found: &Diagnostics) -> Json {
    let mut out = arguments.clone();
    for name in &found.unknown {
        remove(&mut out, name.as_str());
    }
    out
}

/// Массовый режим, который не включён, отклоняется.
fn check_mass(name: &str, arguments: &Json) -> Result<(), RpcError> {
    if let Some(param) = schema::mass_mode_param(name) {
        if let Some(value) = arguments.get(param) {
            if !value.is_null() {
                return Err(RpcError::invalid_params(format!(
                    "массовый режим ('{param}') для tool '{name}' выключен — добавьте его в \
                     [mcp].mass_mode_tools (daemon.toml) либо передайте одиночный параметр"
                )));
            }
        }
    }
    Ok(())
}

fn check_params(name: &str, arguments: &Json, found: &Diagnostics) -> Result<(), RpcError> {
    if !schema::is_multi_repo(name) && arguments.get("repos").is_some() {
        let message = "repos не поддерживается этим инструментом";
        return Err(RpcError::invalid_params(message.to_string()));
    }
    if name == "list_files" && !found.unknown.is_empty() {
        for filter in FILE_FILTERS {
            if !is_blank(arguments.get(filter)) {
                return Ok(());
            }
        }
        let mut error = RpcError::invalid_params(format!(
            "Неизвестные параметры list_files: {}. Уточните фильтр. {}",
            found.unknown.join(", "),
            found.allowed_note()
        ));
        let names = texts(found.unknown.as_slice());
        error.data = Some(Json::Object(vec![field("unknown_params", names)]));
        return Err(error);
    }
    Ok(())
}
