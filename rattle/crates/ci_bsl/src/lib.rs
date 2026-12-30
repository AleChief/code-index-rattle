//! Всё о 1С одним крейтом: когда строить данные, где их хранить, какие инструменты добавить.
//!
//! Сервер держит [`Bsl`] рядом с `Index` и меняет их вместе: `open` при запуске,
//! `refreshed` после обновления индекса, `save` — только у владельца блокировки.

mod aside;
mod compare;
mod detect;
mod order;
mod renew;
mod sql;
pub mod stamp;
mod words;

use ci_base::index::Index;
use ci_base::paths::{BSL_CHANGES_FILE, BSL_FILE, data_file};
use ci_bsl_base::{BslData, MetadataModule, SourceFile};
pub use ci_bsl_graph::terms::ProcedureTerms;
use ci_bsl_graph::terms::procedure_terms;
use ci_bsl_meta::edt::detect_srcs;
use ci_bsl_meta::files::Repo;
use ci_bsl_store::Tables;
use ci_bsl_tools::BslRepo;
use ci_json::Json;
use ci_tools::{Limits, Reply, ToolSpec};
use compare::Difference;
pub use detect::{applies, is_configuration};
pub use stamp::Outside;
use stamp::{Hash, Side, Stamp, drift};
use std::io;
use std::sync::{Mutex, MutexGuard};

/// Расхождение, которого `drift` не вернёт: данные перестроятся при первом же обновлении.
const MIXED: Hash = [0xFF; 32];

/// Если изменилась такая доля файлов, быстрее построить всё с нуля.
const MOST: usize = 4;

/// Общие инструменты, в ответы которых входят привязки 1С.
const BOUND: [&str; 9] = [
    "find_path",
    "find_symbol",
    "get_call_tree",
    "get_callees",
    "get_callers",
    "get_function",
    "grep_body",
    "grep_code",
    "search_function",
];

/// Таблицы выгрузки: всё, кроме того, что берётся из кода.
fn config(repo: &Repo, index: &Index) -> BslData {
    let mut data = BslData::default();
    ci_bsl_meta::collect_from(repo, index, &mut data);
    let own_links = data.data_links.len();
    ci_bsl_parts::collect_from(repo, index, &mut data);
    if !detect_srcs(repo).is_empty() {
        order::join_links(&mut data, own_links);
    }
    data
}

/// Все данные с нуля и слова процедур. Порядок обязателен: граф опирается на объекты,
/// модули и формы.
fn build_all(repo: &Repo, index: &Index) -> (BslData, Vec<ProcedureTerms>) {
    let mut data = config(repo, index);
    ci_bsl_graph::collect(index, &mut data);
    let terms = procedure_terms(index, &mut data);
    (data, terms)
}

/// Все данные с нуля.
pub fn build(index: &Index) -> BslData {
    build_all(&Repo::open(index.root.as_str()), index).0
}

/// Данные 1С одного репозитория. Относятся к тому `Index`, по которому построены: после
/// обновления индекса нужен `refreshed`.
pub struct Bsl {
    data: Tables,
    digest: Hash,
    /// Файлы не из индекса с их хешами, чтобы не перечитывать неизменившиеся.
    sides: Mutex<Vec<Side>>,
    /// Во время построения файлы на диске не совпадали с индексом. Такие данные годятся
    /// для ответов, но не для хранения.
    drift: Option<Hash>,
    /// Данные читаются из `bsl.rattle`, а не лежат в памяти.
    is_stored: bool,
    /// Слова от модели получены здесь и ещё не записаны: в файле — старше.
    has_new_words: bool,
    /// Почему не читаются слова от модели из файла, место которого займут эти данные.
    unread: Option<String>,
    /// Что сделал с таким файлом `save`.
    warning: Option<String>,
}

/// Читает `bsl.rattle`, а если файл не подходит — строит данные. На диск не пишет.
///
/// Вызывать, только если репозиторий относится к 1С: см. [`applies`].
///
/// # Ошибки
///
/// Данные слишком велики для своего формата.
pub fn open(index: &Index, root: &str) -> io::Result<Bsl> {
    let file = data_file(root, BSL_FILE);
    let stored = match Tables::open(file.as_str()) {
        Ok(stored) => stored,
        Err(error) => {
            // Прежний файл могли отложить, а новый записать не успеть.
            let is_aside =
                error.kind() == io::ErrorKind::NotFound && aside::last(file.as_str()).is_some();
            let words = if is_aside {
                Err(io::Error::other("файла нет, есть только отложенный раньше"))
            } else {
                Tables::enriched_in(file.as_str())
            };
            return construct(index, &[], words);
        }
    };
    let stamp = Stamp::take(index, &stored.sides().unwrap_or_default());
    // `verify` разбирает и слова от модели: без них данные не целы, даже если суммы сошлись.
    if stored.verify().is_ok() {
        if stamp.digest == stored.digest() {
            return Ok(assemble(stored, stamp, None, true));
        }
        if let Some(bsl) = renewed(&stored, index, &stamp) {
            return Ok(bsl);
        }
    }
    construct(index, &stamp.sides, stored.enriched())
}

/// То же для читателя: владелец индекса только что сверил файл с папкой, поэтому обходить её
/// незачем. `None` — файл от другого индекса или испорчен, нужен `open`.
pub fn read(index: &Index, root: &str) -> Option<Bsl> {
    let stored = Tables::open(data_file(root, BSL_FILE).as_str()).ok()?;
    let stamp = Stamp {
        digest: stored.digest(),
        sides: stored.sides().ok()?,
    };
    if stamp::digest(index, &stamp.sides) != stamp.digest {
        return None;
    }
    Some(assemble(stored, stamp, None, true))
}

/// Оставляет от сохранённых данных только слова от модели: остальное следующий [`open`]
/// построит с нуля. Файл, из которого слова не читаются, не трогает: они стоят денег, а такие
/// данные `open` не примет и сам. Вызывает только владелец блокировки.
///
/// # Ошибки
///
/// Файл не удалось заменить или удалить.
pub fn forget(root: &str) -> io::Result<()> {
    let file = data_file(root, BSL_FILE);
    let Ok(enriched) = Tables::enriched_in(file.as_str()) else {
        return Ok(());
    };
    if !enriched.is_empty() {
        return only_words(&enriched)?.save(file.as_str());
    }
    for name in [BSL_CHANGES_FILE, BSL_FILE] {
        match std::fs::remove_file(data_file(root, name)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    Ok(())
}

/// Файл без таблиц: с таким отпечатком они при открытии всегда строятся заново.
fn only_words(enriched: &[ProcedureTerms]) -> io::Result<Tables> {
    ci_bsl_store::build(&BslData::default(), enriched, &MIXED, &[])
}

/// Состояние файлов после построения и расхождение данных с ним. Файл мог измениться, пока его
/// читали: тогда данные — смесь двух состояний. `before` и `drifted` — что было до чтения,
/// `repo` — через что читалась выгрузка; `None` — её не читали.
fn finish(
    index: &Index,
    before: &Stamp,
    drifted: Option<Hash>,
    repo: Option<&Repo>,
) -> (Stamp, Option<Hash>) {
    let (after, is_same) = match repo {
        Some(repo) => Stamp::after(index, before, repo),
        None => {
            let after = Stamp::take(index, &before.sides);
            let is_same = after.digest == before.digest;
            (after, is_same)
        }
    };
    let is_mixed = !is_same || drift(index) != drifted;
    (after, if is_mixed { Some(MIXED) } else { drifted })
}

/// `enriched` — слова от модели, они переходят в новые данные. Если прочитать их не удалось,
/// данные строятся без них, но `save` прежний файл сохранит.
fn construct(
    index: &Index,
    known: &[Side],
    enriched: io::Result<Vec<ProcedureTerms>>,
) -> io::Result<Bsl> {
    let (enriched, unread) = match enriched {
        Ok(enriched) => (enriched, None),
        Err(error) => (Vec::new(), Some(error.to_string())),
    };
    let before = Stamp::take(index, known);
    let drifted = drift(index);
    let repo = Repo::open(index.root.as_str());
    let (data, terms) = build_all(&repo, index);
    let (after, drift) = finish(index, &before, drifted, Some(&repo));
    let terms = words::join(terms, &words::alive(index, enriched));
    let tables = ci_bsl_store::build(&data, &terms, &after.digest, &after.sides)?;
    let mut bsl = assemble(tables, after, drift, false);
    bsl.unread = unread;
    Ok(bsl)
}

/// Чем состояние `index` и `stamp` отличается от того, по которому построены `old`. `None` —
/// слишком многим или `old` не читаются.
fn difference(old: &Tables, index: &Index, stamp: &Stamp) -> Option<(Vec<SourceFile>, Difference)> {
    let files = old.slice::<SourceFile>(0, old.count::<SourceFile>()).ok()?;
    let mut difference = Difference::new(&files, index);
    if difference.changed.len() + difference.removed.len() > difference.files.len() / MOST {
        return None;
    }
    difference.add_sides(&old.sides().ok()?, &stamp.sides);
    Some((files, difference))
}

/// Данные для `index` из прежних `old`. `None` — проще построить с нуля: изменилось слишком
/// много или прежние данные не читаются.
fn renewed(old: &Tables, index: &Index, stamp: &Stamp) -> Option<Bsl> {
    let (files, difference) = difference(old, index, stamp)?;
    if !difference.reads_disk(index) {
        let patch = renew::renew(old, &files, &difference, index, None, None).ok()?;
        let tables = patch.finish(&stamp.digest, &stamp.sides).ok()?;
        return Some(assemble(tables, stamp.clone(), None, false));
    }
    let drifted = drift(index);
    let repo = Repo::open(index.root.as_str());
    let (config, repo) = if difference.is_config {
        (Some(config(&repo, index)), Some(&repo))
    } else {
        (None, None)
    };
    let patch = renew::renew(old, &files, &difference, index, config, None).ok()?;
    let (after, drift) = finish(index, stamp, drifted, repo);
    let tables = patch.finish(&after.digest, &after.sides).ok()?;
    Some(assemble(tables, after, drift, false))
}

fn assemble(data: Tables, stamp: Stamp, drift: Option<Hash>, is_stored: bool) -> Bsl {
    Bsl {
        data,
        digest: stamp.digest,
        sides: Mutex::new(stamp.sides),
        drift,
        is_stored,
        has_new_words: false,
        unread: None,
        warning: None,
    }
}

impl Bsl {
    fn sides(&self) -> MutexGuard<'_, Vec<Side>> {
        match self.sides.lock() {
            Ok(sides) => sides,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    /// Данные для нового `index` того же репозитория. `None` — прежние годятся и для него.
    pub fn refreshed(&self, index: &Index) -> io::Result<Option<Bsl>> {
        let known = self.sides().clone();
        let stamp = Stamp::take(index, &known);
        let is_same = stamp.digest == self.digest
            && self.data.problem().is_none()
            && (self.drift.is_none() || self.drift == drift(index));
        if is_same {
            *self.sides() = stamp.sides;
            return Ok(None);
        }
        let file = data_file(index.root.as_str(), BSL_FILE);
        // Пока эти данные лежали в памяти, `enrich` мог записать в файл новые слова.
        let is_ours =
            self.has_new_words || self.data.is_same(file.as_str()) || !aside::is_there(&file);
        if is_ours {
            return Ok(Some(self.recounted(index, stamp)?));
        }
        let words = Tables::enriched_in(file.as_str());
        Ok(Some(
            self.recounted(index, stamp)?.with_written(index, words)?,
        ))
    }

    /// Данные для `index`, в котором что-то изменилось.
    fn recounted(&self, index: &Index, stamp: Stamp) -> io::Result<Bsl> {
        let mut stored = Tables::open(data_file(index.root.as_str(), BSL_FILE).as_str()).ok();
        // Эти данные мог уже записать другой процесс.
        let is_ready = match &stored {
            Some(stored) => stored.digest() == stamp.digest && self.is_replaced_by(stored),
            None => false,
        };
        if is_ready {
            if let Some(stored) = stored.take() {
                return Ok(assemble(stored, stamp, None, true));
            }
        }
        if self.is_settled() && self.data.problem().is_none() {
            if let Some(mut bsl) = renewed(&self.data, index, &stamp) {
                bsl.has_new_words = self.has_new_words;
                bsl.unread = self.unread.clone();
                return Ok(bsl);
            }
        }
        // В файле осталось последнее целое состояние.
        if let Some(stored) = &stored {
            if self.is_replaced_by(stored) {
                if let Some(bsl) = renewed(stored, index, &stamp) {
                    return Ok(bsl);
                }
            }
        }
        let mut bsl = construct(index, &stamp.sides, self.data.enriched())?;
        bsl.has_new_words = self.has_new_words;
        if bsl.unread.is_none() {
            bsl.unread = self.unread.clone();
        }
        Ok(bsl)
    }

    /// Цел ли файл и есть ли в нём все слова от модели: ещё не записанные терять нельзя.
    fn is_replaced_by(&self, stored: &Tables) -> bool {
        if stored.verify().is_err() {
            return false;
        }
        match (stored.enriched(), self.data.enriched()) {
            (Ok(stored), Ok(own)) => stored == own,
            (Ok(_), Err(_)) => true,
            (Err(_), _) => false,
        }
    }

    /// Те же данные вместе со словами `words` из файла, который записал другой процесс.
    fn with_written(
        mut self,
        index: &Index,
        words: io::Result<Vec<ProcedureTerms>>,
    ) -> io::Result<Bsl> {
        let words = match words {
            Ok(words) => words,
            Err(error) => {
                self.unread = Some(error.to_string());
                return Ok(self);
            }
        };
        self.unread = None;
        let own = self.data.enriched()?;
        let newer = words::alive(index, words::missing(&own, words));
        if newer.is_empty() {
            return Ok(self);
        }
        let mut bsl = self.with_terms(&words::join(self.data.terms().to_vec(), &newer))?;
        bsl.has_new_words = false;
        Ok(bsl)
    }

    /// Те же данные со словами от модели, которые записал в файл другой процесс. `None` — новых там
    /// нет или файл не читается. `index` — тот, к которому эти данные.
    ///
    /// `enrich` всё время пишет данные такими, какими застал их в начале. Файлы с тех пор могли
    /// измениться, поэтому всё, кроме слов, остаётся к нынешнему состоянию.
    pub fn with_new_words(&self, index: &Index) -> io::Result<Option<Bsl>> {
        let file = data_file(index.root.as_str(), BSL_FILE);
        let Ok(stored) = Tables::open(file.as_str()) else {
            return Ok(None);
        };
        let Ok(words) = stored.enriched() else {
            return Ok(None);
        };
        let own = self.data.enriched()?;
        let covers_own = words::covers(&words, &own);
        let newer = words::alive(index, words::missing(&own, words));
        if newer.is_empty() {
            return Ok(None);
        }
        // Файл годится в основу: собирать все таблицы в памяти в разы дороже.
        if covers_own && self.is_settled() && stored.verify().is_ok() {
            let stamp = Stamp {
                digest: self.digest,
                sides: self.sides().clone(),
            };
            if stored.digest() == self.digest {
                return Ok(Some(assemble(stored, stamp, None, true)));
            }
            if let Some(bsl) = self.rebased(&stored, index, stamp) {
                return Ok(Some(bsl));
            }
        }
        let mut bsl = self.with_terms(&words::join(self.data.terms().to_vec(), &newer))?;
        bsl.has_new_words = self.has_new_words;
        Ok(Some(bsl))
    }

    /// Эти же данные, но основа у них — `base`, построенные для другого состояния, и слова оттуда.
    /// С диска ничего не читается. `None` — так не выйдет.
    fn rebased(&self, base: &Tables, index: &Index, stamp: Stamp) -> Option<Bsl> {
        let (files, difference) = difference(base, index, &stamp)?;
        if difference.reads_code(index) {
            return None;
        }
        let (config, usages) = if difference.is_config {
            let (config, usages) = renew::config_of(&self.data).ok()?;
            (
                Some(config),
                if difference.is_xml {
                    Some(usages)
                } else {
                    None
                },
            )
        } else {
            (None, None)
        };
        let patch = renew::renew(base, &files, &difference, index, config, usages).ok()?;
        let tables = patch.finish(&stamp.digest, &stamp.sides).ok()?;
        Some(assemble(tables, stamp, None, false))
    }

    /// Места, которых обход не видит, а данные от них зависят. За ними следит владелец
    /// индекса: см. [`Outside::is_changed`].
    pub fn outside(&self, index: &Index) -> Outside {
        Outside::new(index.root.as_str(), &self.sides())
    }

    /// Слова процедур, по которым ищет `search_terms`.
    pub fn terms(&self) -> &[ProcedureTerms] {
        self.data.terms()
    }

    /// Новый снимок, где слова процедур заменены на `terms`, а остальное прежнее.
    ///
    /// После `save` и новой сборки остаются только слова от модели, то есть с подписью не
    /// `mech:…`. Остальные считаются заново.
    pub fn with_terms(&self, terms: &[ProcedureTerms]) -> io::Result<Bsl> {
        let stamp = Stamp {
            digest: self.digest,
            sides: self.sides().clone(),
        };
        let data = ci_bsl_store::with_terms(&self.data, &stamp.sides, terms)?;
        let mut bsl = assemble(data, stamp, self.drift, false);
        bsl.has_new_words = true;
        bsl.unread = self.unread.clone();
        Ok(bsl)
    }

    /// Те же данные без строк прежних состояний: в файле, к которому записаны изменения, они
    /// остаются.
    pub fn whole(&self) -> io::Result<Bsl> {
        let stamp = Stamp {
            digest: self.digest,
            sides: self.sides().clone(),
        };
        let mut bsl = assemble(self.data.whole()?, stamp, self.drift, false);
        bsl.has_new_words = self.has_new_words;
        bsl.unread = self.unread.clone();
        Ok(bsl)
    }

    /// Пишет `bsl.rattle`, если там ещё не эти данные, и дальше читает их оттуда: в памяти
    /// они занимали бы десятки мегабайт. Вызывает только владелец блокировки.
    ///
    /// Если из прежнего файла не прочитались слова от модели, он остаётся рядом под другим
    /// именем, а [`Bsl::take_warning`] говорит об этом.
    pub fn save(&mut self, index: &Index) -> io::Result<()> {
        if let Some(problem) = index.problem() {
            // Данные построены по индексу, который прочитан не весь.
            return Err(io::Error::other(problem));
        }
        let file = data_file(index.root.as_str(), BSL_FILE);
        if self.drift.is_some() {
            return self.save_enriched(file.as_str());
        }
        // Концовка у файла с испорченной страницей та же, поэтому данные, построенные
        // взамен его, пишутся заново.
        let is_there = self.data.is_same(file.as_str())
            && (self.is_stored
                || Tables::open(file.as_str()).is_ok_and(|stored| stored.verify().is_ok()));
        if !is_there {
            self.set_aside(file.as_str())?;
            self.data.save(file.as_str())?;
        }
        if !self.is_stored {
            self.data = Tables::open(file.as_str())?;
            self.is_stored = true;
        }
        self.has_new_words = false;
        self.unread = None;
        Ok(())
    }

    /// Пока данные — смесь двух состояний, хранить можно только слова от модели.
    fn save_enriched(&mut self, file: &str) -> io::Result<()> {
        let enriched = self.data.enriched()?;
        if enriched.is_empty() {
            return Ok(());
        }
        let is_there = match Tables::enriched_in(file) {
            Ok(words) => words == enriched,
            Err(_) => false,
        };
        if !is_there {
            let words = only_words(&enriched)?;
            self.set_aside(file)?;
            words.save(file)?;
        }
        self.has_new_words = false;
        Ok(())
    }

    /// Откладывает прежний файл, если слова от модели из него прочитать не удалось.
    fn set_aside(&mut self, file: &str) -> io::Result<()> {
        let Some(reason) = &self.unread else {
            return Ok(());
        };
        let mut warning = format!(
            "слова от модели из {file} не прочитаны ({reason}), данные 1С построены без них. \
             Верните файл из резервной копии или повторите `enrich`"
        );
        if let Some(kept) = aside::set(file)? {
            warning.push_str("; прежний файл сохранён как ");
            warning.push_str(kept.as_str());
        }
        self.warning = Some(warning);
        self.unread = None;
        Ok(())
    }

    /// Предупреждение для журнала; отдаётся один раз.
    pub fn take_warning(&mut self) -> Option<String> {
        self.warning.take()
    }

    /// `false` — данные построены из смеси двух состояний, и хранить их нельзя.
    pub fn is_settled(&self) -> bool {
        self.drift.is_none()
    }

    /// Читаются ли данные из `bsl.rattle`.
    pub fn is_stored(&self) -> bool {
        self.is_stored
    }

    /// Почему данные прочитаны не полностью: такие нужно открыть заново.
    pub fn problem(&self) -> Option<&str> {
        self.data.problem()
    }

    pub fn data(&self) -> &Tables {
        &self.data
    }

    /// Модули конфигурации для `git_changes_by_object`.
    pub fn modules(&self) -> &[MetadataModule] {
        self.data.modules()
    }

    /// Инструменты 1С по возрастанию имени, как в `tools/list` оригинала.
    pub fn specs(&self) -> Vec<ToolSpec> {
        specs()
    }

    /// Знание о 1С для `ci_tools::call_sources` и `ci_git`. `index` — тот же, по которому
    /// построены данные.
    pub fn bindings<'a>(&'a self, alias: &'a str, index: &'a Index) -> BslRepo<'a> {
        BslRepo {
            alias,
            index,
            data: &self.data,
        }
    }
}

/// То же, что `Bsl::specs`, без открытого репозитория.
pub fn specs() -> Vec<ToolSpec> {
    let mut out = ci_bsl_tools::specs();
    out.append(&mut sql::specs());
    out.sort_by(|a: &ToolSpec, b: &ToolSpec| a.name.cmp(b.name));
    out
}

/// Ответ по одному репозиторию 1С. `None` — спрашивайте `ci_tools`: это другой инструмент
/// или запрос к набору репозиториев.
pub fn call(
    alias: &str,
    index: &Index,
    bsl: &Bsl,
    name: &str,
    args: &Json,
    limits: &Limits,
) -> Option<Reply> {
    let reply = answer(alias, index, bsl, name, args, limits)?;
    match ci_tools::damage(index, &bsl.bindings(alias, index)) {
        Some(error) => Some(Reply {
            text: error.to_text(),
            is_error: false,
        }),
        None => Some(reply),
    }
}

fn answer(
    alias: &str,
    index: &Index,
    bsl: &Bsl,
    name: &str,
    args: &Json,
    limits: &Limits,
) -> Option<Reply> {
    let repo = bsl.bindings(alias, index);
    if name == sql::NAME {
        return sql::call(&repo, args, limits);
    }
    if let Some(reply) = ci_bsl_tools::call(&repo, name, args, limits) {
        return Some(reply);
    }
    if !BOUND.contains(&name) || args.get("repos").is_some() {
        return None;
    }
    Some(ci_tools::call_bound(
        alias, index, name, args, limits, &repo,
    ))
}
