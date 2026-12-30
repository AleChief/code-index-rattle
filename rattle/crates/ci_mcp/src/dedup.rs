//! Отсев повторной выдачи: строка результата, уже отданная в этой сессии, второй раз не
//! отдаётся — модель видела её в своём контексте.
//!
//! Правила из `serve_dedup.rs` оригинала. Опущенное всегда помечено: молча укороченный список
//! неотличим от честного «данных нет», и модель по нему решила бы, что код не используется.
//! Отпечаток строки считается вместе с областью «инструмент|репо»: иначе одинаковые строки
//! двух баз гасили бы друг друга.

use crate::fields::{get_mut, set};
use ci_base::hash::sha256;
use ci_json::Json;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Mutex, MutexGuard};

/// По-английски намеренно: от этой фразы зависит вывод «мёртвый код или нет», а слабые модели
/// понимают английский надёжнее.
const HINT_ELIDED: &str = "Some rows were omitted here because they were already delivered earlier in THIS session. An empty or shortened list does NOT mean the data is absent — do not conclude that the code is unused. Look for the earlier result above in your context; if it is no longer there, query again by other means.";
const ELIDED: &str = "rows_elided_already_delivered";

/// Пределы памяти. При переполнении сессии новые строки перестают запоминаться, при
/// переполнении общего предела забываются самые давние сессии.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    pub rows_per_session: usize,
    pub sessions: usize,
    pub rows: usize,
}

pub const STANDARD: Limits = Limits {
    rows_per_session: 50_000,
    sessions: 2_000,
    rows: 2_000_000,
};

#[derive(Default)]
pub struct History {
    /// Отпечатки отданных строк по сессиям.
    rows: HashMap<String, HashSet<u64>>,
    /// Сессии от самой давней выдачи к самой свежей.
    order: VecDeque<String>,
    total: usize,
    /// Живые сессии HTTP; `None` — сессиями никто не управляет. Ответ, который досчитался
    /// после закрытия сессии, не должен вернуть её историю.
    registered: Option<HashSet<String>>,
    elided: u64,
}

pub struct Dedup {
    is_enabled: bool,
    limits: Limits,
    history: Mutex<History>,
}

/// Новые отпечатки одной области, ещё не отданные клиенту.
struct Pending {
    scope: String,
    prints: HashSet<u64>,
    elided: usize,
}

/// Ответ, который готовится к отправке. Пока он жив, память занята им одним; до `commit`
/// в ней ничего не меняется.
pub struct Delivery<'a> {
    owner: &'a Dedup,
    /// `None` — сессии нет или отсев выключен: ответ идёт как есть.
    history: Option<MutexGuard<'a, History>>,
    session: String,
    /// Новые отпечатки уже обработанных частей этого ответа.
    staged: HashSet<u64>,
    pending: Vec<Pending>,
}

/// Отпечаток строки: первые восемь байт SHA-256 от области и текста с ключами по порядку.
fn fingerprint(scope: &str, row: &Json) -> u64 {
    let mut row = row.clone();
    row.sort_keys();
    let mut bytes = scope.as_bytes().to_vec();
    // Разделитель: область не должна слипаться со строкой.
    bytes.push(0);
    bytes.extend_from_slice(row.to_text().as_bytes());
    let digest = sha256(bytes.as_slice());
    let mut first = [0u8; 8];
    first.copy_from_slice(&digest[..8]);
    u64::from_le_bytes(first)
}

/// Строки результата: `result.rows` или сам `result`, если он массив.
fn rows_of(payload: &mut Json) -> Option<&mut Vec<Json>> {
    match get_mut(payload, "result")? {
        Json::Array(rows) => Some(rows),
        Json::Object(fields) => {
            for (name, value) in fields {
                if name.as_str() == "rows" {
                    return match value {
                        Json::Array(rows) => Some(rows),
                        _ => None,
                    };
                }
            }
            None
        }
        _ => None,
    }
}

/// Отпечатки строк ответа по порядку. Считаются до `begin`: SHA-256 большого ответа под общей
/// блокировкой задержал бы чужие сессии.
pub fn prints_of(scope: &str, payload: &mut Json) -> Vec<u64> {
    let mut out = Vec::new();
    if let Some(rows) = rows_of(payload) {
        for row in rows.iter() {
            out.push(fingerprint(scope, row));
        }
    }
    out
}

/// Ставит отметку рядом со строками: у таблицы — внутрь `result`, у массива — рядом с ним.
/// Чужую подсказку не затирает.
fn mark(payload: &mut Json, elided: usize) {
    let is_table = match payload.get("result") {
        Some(result) => result.as_object().is_some(),
        None => false,
    };
    let owner = if is_table {
        match get_mut(payload, "result") {
            Some(result) => result,
            None => return,
        }
    } else {
        payload
    };
    set(
        owner,
        ELIDED,
        Json::Int(i64::try_from(elided).unwrap_or(i64::MAX)),
    );
    if owner.get("hint").is_none() {
        set(owner, "hint", Json::text(HINT_ELIDED));
    }
    owner.sort_keys();
}

impl Dedup {
    pub fn new(is_enabled: bool, limits: Limits) -> Dedup {
        Dedup {
            is_enabled,
            limits,
            history: Mutex::new(History::default()),
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.is_enabled
    }

    fn lock(&self) -> MutexGuard<'_, History> {
        match self.history.lock() {
            Ok(history) => history,
            Err(error) => error.into_inner(),
        }
    }

    /// С этого момента история есть только у сессий, о которых сообщили через `register`.
    pub fn manage_sessions(&self) {
        self.lock().registered = Some(HashSet::new());
    }

    pub fn register(&self, session: &str) {
        if self.is_enabled {
            if let Some(registered) = &mut self.lock().registered {
                registered.insert(session.to_string());
            }
        }
    }

    pub fn forget(&self, session: &str) {
        let mut history = self.lock();
        if let Some(registered) = &mut history.registered {
            registered.remove(session);
        }
        history.drop_rows(session);
    }

    /// Забывает выданное всем сессиям и возвращает их число. Нужно, когда модель потеряла часть
    /// контекста, а сессия при этом не прервалась: изнутри протокола этого не видно.
    pub fn reset(&self) -> usize {
        let mut history = self.lock();
        let count = history.rows.len();
        history.rows = HashMap::new();
        history.order = VecDeque::new();
        history.total = 0;
        count
    }

    /// Сессий с историей и всего опущенных строк.
    pub fn stats(&self) -> (usize, u64) {
        let history = self.lock();
        (history.rows.len(), history.elided)
    }

    /// Готовит ответ к отправке в сессию `session`.
    pub fn begin(&self, session: Option<&str>) -> Delivery<'_> {
        let mut delivery = Delivery {
            owner: self,
            history: None,
            session: String::new(),
            staged: HashSet::new(),
            pending: Vec::new(),
        };
        if let Some(session) = session {
            if self.is_enabled {
                let history = self.lock();
                if history.is_registered(session) {
                    delivery.session = session.to_string();
                    delivery.history = Some(history);
                }
            }
        }
        delivery
    }

    /// Обрабатывает и сразу считает отданным ответ из одной части.
    pub fn process(&self, session: Option<&str>, scope: &str, payload: &mut Json) -> usize {
        if session.is_none() || !self.is_enabled {
            return 0;
        }
        let prints = prints_of(scope, payload);
        let mut delivery = self.begin(session);
        let elided = delivery.process(scope, prints.as_slice(), payload);
        delivery.commit(&[scope.to_string()]);
        elided
    }
}

impl<'a> Delivery<'a> {
    /// Убирает из части ответа уже отданное и запоминает новое до `commit`. `row_prints` —
    /// отпечатки её строк из `prints_of`. Возвращает число убранных строк.
    pub fn process(&mut self, scope: &str, row_prints: &[u64], payload: &mut Json) -> usize {
        let Some(history) = &self.history else {
            return 0;
        };
        let Some(rows) = rows_of(payload) else {
            return 0;
        };
        let known = history.rows.get(self.session.as_str());
        let used = match known {
            Some(known) => known.len() + self.staged.len(),
            None => self.staged.len(),
        };
        let mut available = self.owner.limits.rows_per_session.saturating_sub(used);
        let mut prints = HashSet::new();
        let mut kept = Vec::new();
        let mut elided = 0;
        for (row, print) in std::mem::take(rows)
            .into_iter()
            .zip(row_prints.iter().copied())
        {
            let is_known = match known {
                Some(known) => known.contains(&print),
                None => false,
            };
            if is_known || self.staged.contains(&print) {
                elided += 1;
                continue;
            }
            if available > 0 && prints.insert(print) {
                available -= 1;
            }
            kept.push(row);
        }
        *rows = kept;
        if elided > 0 {
            mark(payload, elided);
        }
        // Повторы новой строки внутри одной части остаются: опускать их могут только следующие.
        for print in &prints {
            self.staged.insert(*print);
        }
        self.pending.push(Pending {
            scope: scope.to_string(),
            prints,
            elided,
        });
        elided
    }

    /// Запоминает области `scopes`: только они дошли до клиента.
    pub fn commit(self, scopes: &[String]) {
        let Some(mut history) = self.history else {
            return;
        };
        let mut delivered = self.pending;
        delivered.retain(|part| scopes.contains(&part.scope));
        history.commit(self.owner.limits, self.session.as_str(), delivered);
    }
}

impl History {
    fn is_registered(&self, session: &str) -> bool {
        match &self.registered {
            Some(registered) => registered.contains(session),
            None => true,
        }
    }

    fn drop_rows(&mut self, session: &str) {
        if let Some(rows) = self.rows.remove(session) {
            self.total -= rows.len();
        }
        self.order.retain(|known| known.as_str() != session);
    }

    fn commit(&mut self, limits: Limits, session: &str, pending: Vec<Pending>) {
        for part in pending {
            if part.prints.is_empty() && part.elided == 0 {
                continue;
            }
            if self.rows.contains_key(session) {
                self.order.retain(|known| known.as_str() != session);
            } else {
                self.rows.insert(session.to_string(), HashSet::new());
            }
            self.order.push_back(session.to_string());
            if let Some(seen) = self.rows.get_mut(session) {
                for print in part.prints {
                    if seen.len() >= limits.rows_per_session {
                        break;
                    }
                    if seen.insert(print) {
                        self.total += 1;
                    }
                }
            }
            self.elided += part.elided as u64;
        }
        while self.rows.len() > limits.sessions || self.total > limits.rows {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            self.drop_rows(oldest.as_str());
        }
    }
}
