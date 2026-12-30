//! Команда `enrich`: слова для поиска процедур 1С от языковой модели.
//!
//! Слова ложатся рядом с посчитанными по имени и комментарию, их видит `search_terms`.
//! Подпись — кто их дал: `<provider>:<model>`.

use crate::chat::{self, Chat};
use crate::cli::Parsed;
use crate::commands;
use ci_base::index::{Index, Ref};
use ci_base::paths::{INDEX_FILE, data_file};
use ci_bsl_base::Name;
use ci_config::daemon::{self, Enrichment};
use ci_config::home;
use ci_daemon::extra::{Extra, ProcedureTerms};
use ci_daemon::{languages, log};
use ci_index::config::read_regular;
use ci_json::Json;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Модель, которой обработана вся папка.
const SIGNATURE_FILE: &str = "enrichment.json";
/// Одновременных запросов не больше, даже если `batch_size` больше.
const MAX_PARALLEL: usize = 32;
/// Сохранение переписывает файл данных 1С целиком, поэтому оно не после каждого ответа. Но ответы
/// модели стоят денег, а программу могут прервать: пауза не длиннее, чем нужно, чтобы запись
/// занимала не больше 1/20 времени, и не длиннее минуты.
const SAVE_EVERY: Duration = Duration::from_secs(1);
const SAVE_SHARE: u32 = 20;
const SAVE_AT_LEAST: Duration = Duration::from_secs(60);

#[derive(Default)]
struct Totals {
    attempted: usize,
    written: usize,
    empty: usize,
    failed: usize,
}

enum Outcome {
    Done(Totals),
    /// Отправку не подтвердили. Сколько процедур ушло бы модели.
    Unconfirmed(usize),
}

pub fn run(command: &Parsed) -> Result<String, String> {
    let settings = settings(command.get("config"))?;
    chat::check_url(settings.url.as_str())?;
    let signature = settings.signature();
    log::info(format!("enrichment: signature={signature}"));
    let path = command.get("path").unwrap_or(".");
    let root = home::canonical(path);
    let file = data_file(root.as_str(), INDEX_FILE);
    if !home::exists(file.as_str()) {
        return Err(format!(
            "Индекс не найден: {file}. Сначала запустите `{} index {path}`.",
            crate::cli::PROGRAM
        ));
    }
    let lock = match commands::acquire(root.as_str(), "Обогащение пути") {
        Ok(lock) => lock,
        Err(error) => return Err(error.to_string()),
    };
    let outcome = enrich(root.as_str(), &settings, signature.as_str(), command);
    lock.release();
    match outcome? {
        Outcome::Done(totals) => Ok(format!(
            "enrichment: attempted={}, written={}, empty={}, failed={}\n",
            totals.attempted, totals.written, totals.empty, totals.failed
        )),
        Outcome::Unconfirmed(count) => Ok(format!(
            "enrichment: модели ничего не отправлено. К отправке процедур: {count}, модель \
             {signature}. Поиск search_terms работает и без неё, по словам, посчитанным при \
             индексации. Отправить — тот же запуск с ключом --confirm, для пробы вместе с \
             --limit 5.\n"
        )),
    }
}

fn settings(file: Option<&str>) -> Result<Enrichment, String> {
    let config = match file {
        Some(file) => match daemon::load(file) {
            Ok(config) => config,
            Err(error) => return Err(format!("чтение {file}: {error}")),
        },
        None => match daemon::load_or_default() {
            Ok(config) => config,
            Err(error) => return Err(format!("чтение daemon.toml по умолчанию: {error}")),
        },
    };
    let Some(settings) = config.enrichment else {
        return Err(
            "В daemon.toml нет секции [enrichment] — добавьте её и установите enabled=true."
                .to_string(),
        );
    };
    if !settings.enabled {
        return Err(
            "В daemon.toml [enrichment].enabled=false — фича выключена. Включите её и повторите \
             команду."
                .to_string(),
        );
    }
    if settings.url.is_empty() || settings.model.is_empty() {
        return Err("В daemon.toml [enrichment] обязательны поля url и model.".to_string());
    }
    Ok(settings)
}

fn enrich(
    root: &str,
    settings: &Enrichment,
    signature: &str,
    command: &Parsed,
) -> Result<Outcome, String> {
    let index = commands::load(root)?;
    let language = languages::language_of(&None, root);
    let extra = Extra::open(&index, root, language.as_deref())?;
    if !extra.is_used() {
        return Err(format!(
            "{root}: это не конфигурация 1С, а слова нужны только инструменту `search_terms`"
        ));
    }
    let mut store = Store::new(root, &index, extra);
    let is_repeat = command.has("reenrich");
    let limit = match command.number("limit") {
        Some(limit) => usize::try_from(limit).unwrap_or(usize::MAX),
        None => usize::MAX,
    };
    // Тексты уходят другой программе, и за каждый платят: на это нужен явный ключ.
    if !is_repeat && !command.has("confirm") {
        return Ok(Outcome::Unconfirmed(store.candidates(false, limit).len()));
    }
    // Слова другой модели: новые смешались бы с ними, поэтому подпись решает человек.
    let is_mixed = match store.signature() {
        None => {
            log::info("enrichment_signature: впервые — записываем после прогона.".to_string());
            false
        }
        Some(stored) if stored == signature => {
            log::info("enrichment_signature: совпадает с конфигом.".to_string());
            false
        }
        Some(stored) if is_repeat => {
            log::info(format!(
                "enrichment_signature mismatch (stored={stored}, current={signature}); \
                 --reenrich перезапишет всё под новую подпись."
            ));
            false
        }
        Some(stored) => {
            log::warn(format!(
                "enrichment_signature в индексе ({stored}) != конфиг ({signature}). Старые слова \
                 остаются и будут смешиваться с новыми; запустите `enrich --reenrich` для \
                 пересборки."
            ));
            true
        }
    };
    let chat = Chat::new(settings)?;
    let places = store.candidates(is_repeat, limit);
    if places.is_empty() {
        log::info("enrichment: нечего обогащать".to_string());
        return Ok(Outcome::Done(Totals::default()));
    }
    let batch = usize::try_from(settings.batch_size).unwrap_or(usize::MAX);
    let batch = batch.clamp(1, MAX_PARALLEL);
    log::info(format!(
        "enrichment: candidates={}, batch_size={batch}, signature={signature}",
        places.len()
    ));
    let mut totals = Totals::default();
    for chunk in places.chunks(batch) {
        let answers = ask(&chat, &index, chunk);
        for (place, answer) in chunk.iter().zip(answers) {
            store.take(*place, signature, answer, &mut totals);
        }
        store.save_sometimes()?;
    }
    store.save()?;
    if command.has("limit") {
        unsigned("прогон был ограничен по числу процедур");
    } else if totals.failed > 0 {
        unsigned("часть процедур завершилась отказом");
    } else if is_mixed {
        unsigned("в индексе слова другой модели, а прогон без --reenrich");
    } else {
        store.sign(signature)?;
    }
    log::info(format!(
        "enrichment: готово — written={}, empty={}, failed={}",
        totals.written, totals.empty, totals.failed
    ));
    Ok(Outcome::Done(totals))
}

fn unsigned(reason: &str) {
    log::warn(format!(
        "enrichment: подпись НЕ обновлена ({reason}). Она означает «вся папка обработана этой \
         моделью»."
    ));
}

/// Ответы на все процедуры куска, по запросу в своём потоке.
fn ask(chat: &Chat, index: &Index, chunk: &[Ref]) -> Vec<Result<Option<String>, String>> {
    std::thread::scope(|scope| {
        let mut threads = Vec::new();
        for place in chunk {
            let row = index.function(*place).unwrap_or_default();
            let body = index.body(place.file, &row.body);
            threads.push(scope.spawn(move || chat.words(row.name.as_str(), body.as_str())));
        }
        let mut answers = Vec::new();
        for thread in threads {
            answers.push(match thread.join() {
                Ok(answer) => answer,
                Err(_) => Err("поток запроса оборвался".to_string()),
            });
        }
        answers
    })
}

fn key(index: &Index, place: Ref) -> String {
    let name = index.function(place).unwrap_or_default().name;
    format!("{}::{name}", index.files[place.file].path)
}

/// Слова процедур и их хранение.
struct Store<'a> {
    root: &'a str,
    index: &'a Index,
    extra: Extra,
    terms: Vec<ProcedureTerms>,
    /// Место в `terms` по ключу процедуры.
    places: HashMap<Name, usize>,
    saved: Instant,
    /// Через сколько после прошлого сохранения нужно следующее.
    pause: Duration,
    is_changed: bool,
}

impl<'a> Store<'a> {
    fn new(root: &'a str, index: &'a Index, extra: Extra) -> Store<'a> {
        let terms = extra.terms().to_vec();
        let mut places = HashMap::new();
        for (at, row) in terms.iter().enumerate() {
            places.insert(row.proc_key.clone(), at);
        }
        Store {
            root,
            index,
            extra,
            terms,
            places,
            saved: Instant::now(),
            // Первые же ответы сохраняются сразу.
            pause: Duration::ZERO,
            is_changed: false,
        }
    }

    /// Процедуры, до которых модель ещё не дошла, а с `all` — все. Посчитанные при индексации слова
    /// есть у каждой, и к работе модели они не относятся.
    fn candidates(&self, all: bool, limit: usize) -> Vec<Ref> {
        let mut out = Vec::new();
        for (file, entry) in self.index.files.iter().enumerate() {
            if entry.language.as_str() != "bsl" {
                continue;
            }
            for item in 0..entry.functions {
                if out.len() >= limit {
                    return out;
                }
                let place = Ref { file, item };
                if all || !self.is_enriched(place) {
                    out.push(place);
                }
            }
        }
        out
    }

    fn is_enriched(&self, place: Ref) -> bool {
        match self.places.get(&Name::from(key(self.index, place))) {
            Some(at) => self.terms[*at].is_enriched(),
            None => false,
        }
    }

    fn take(
        &mut self,
        place: Ref,
        signature: &str,
        answer: Result<Option<String>, String>,
        totals: &mut Totals,
    ) {
        let proc_key = key(self.index, place);
        totals.attempted += 1;
        match answer {
            Ok(Some(terms)) => {
                totals.written += 1;
                self.put(ProcedureTerms {
                    proc_key: Name::from(proc_key),
                    terms: Name::from(terms),
                    signature: Name::from(signature),
                });
            }
            Ok(None) => {
                log::debug(format!("enrichment: пустой ответ для {proc_key}"));
                totals.empty += 1;
            }
            Err(error) => {
                log::warn(format!("enrichment: ошибка для {proc_key}: {error}"));
                totals.failed += 1;
            }
        }
    }

    fn put(&mut self, row: ProcedureTerms) {
        self.is_changed = true;
        match self.places.get(&row.proc_key) {
            Some(at) => self.terms[*at] = row,
            None => {
                self.places.insert(row.proc_key.clone(), self.terms.len());
                self.terms.push(row);
            }
        }
    }

    fn save_sometimes(&mut self) -> Result<(), String> {
        if self.saved.elapsed() < self.pause {
            return Ok(());
        }
        let started = Instant::now();
        self.save()?;
        self.pause = started
            .elapsed()
            .saturating_mul(SAVE_SHARE)
            .clamp(SAVE_EVERY, SAVE_AT_LEAST);
        self.saved = Instant::now();
        Ok(())
    }

    fn save(&mut self) -> Result<(), String> {
        if !self.is_changed {
            return Ok(());
        }
        if let Some(mut extra) = self.extra.with_terms(&self.terms)? {
            if let Err(error) = extra.save(self.index) {
                return Err(format!("{}: слова не сохранены: {error}", self.root));
            }
            self.extra = extra;
        }
        self.is_changed = false;
        Ok(())
    }

    /// Модель, которой обработана вся папка. Если её слов не осталось, прежняя подпись
    /// ничего не значит.
    fn signature(&self) -> Option<String> {
        if !self
            .terms
            .iter()
            .any(|row: &ProcedureTerms| row.is_enriched())
        {
            return None;
        }
        let text = read_regular(data_file(self.root, SIGNATURE_FILE).as_str()).ok()?;
        let value = Json::parse(text.as_str()).ok()?;
        Some(value.get("signature")?.as_str()?.to_string())
    }

    fn sign(&self, signature: &str) -> Result<(), String> {
        let file = data_file(self.root, SIGNATURE_FILE);
        let value = Json::Object(vec![crate::fields::field(
            "signature",
            Json::text(signature),
        )]);
        match std::fs::write(file.as_str(), format!("{}\n", value.to_text())) {
            Ok(()) => Ok(()),
            Err(error) => Err(format!("{file}: {error}")),
        }
    }
}
