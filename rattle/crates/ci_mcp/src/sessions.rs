//! Сессии HTTP-клиентов: номера ответов, повтор потерянного ответа, потоки уведомлений.
//!
//! Правила `rmcp` и `session_recovery.rs` оригинала. Там у сессии есть живой исполнитель,
//! который гаснет от бездействия, и сохранённый `initialize`, из которого он поднимается
//! снова. Здесь исполнителя нет, поэтому после `idle_sec` сессия просто забывает
//! незаконченное и продолжается под тем же номером.

use ci_config::daemon::Sessions as Settings;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, Read};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Отданных ответов в памяти сессии: они большие, а повтор просят сразу.
const KEPT_REPLIES: usize = 16;

/// Предел для отданных ответов всех сессий вместе.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReplyLimits {
    /// Сколько хранится ответ: клиент может потерять соединение и попросить повтор.
    pub time: Duration,
    pub bytes: usize,
}

/// По умолчанию ответ занимает до 48 КБ, и последний ответ каждому из 512 соединений
/// помещается сюда дважды.
pub const STANDARD: ReplyLimits = ReplyLimits {
    time: Duration::from_secs(60),
    bytes: 64 * 1024 * 1024,
};
/// Последних уведомлений в памяти сессии.
const KEPT_NOTICES: usize = 16;
/// Потоков без уведомлений у одной сессии: столько соединений держит клиент, который
/// переподключается, не закрывая прежние.
const MOST_SHADOWS: usize = 32;
/// Сохранённых `initialize` в байтах: одного и всех вместе.
const MOST_HANDSHAKE: usize = 64 * 1024;
const MOST_SAVED: usize = 32 * 1024 * 1024;

/// Чего дождался поток.
#[derive(Debug, Clone, PartialEq)]
pub enum Turn {
    Nothing,
    /// Сообщение и его номер в потоке.
    Message(usize, Arc<String>),
    /// Дальше ничего не будет.
    End,
}

/// Место, с которого клиент просит повтор: `Last-Event-ID`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EventId {
    pub index: usize,
    /// Номер запроса; у потока уведомлений его нет.
    pub request: Option<u64>,
}

struct Reply {
    number: u64,
    /// Поток, который отдаст ответ: повтор забирает его у исходного.
    owner: u64,
    /// Место готового ответа в `Replies`; `None` — он ещё вычисляется.
    kept: Option<u64>,
}

/// Готовые ответы всех сессий: предел памяти и срок у них общие. Сессия, которая замолчала,
/// свои ответы сама не уберёт.
struct Replies {
    /// Номера — в порядке готовности: первый ответ самый старый.
    texts: BTreeMap<u64, Kept>,
    next: u64,
    bytes: usize,
    limits: ReplyLimits,
}

struct Kept {
    text: Arc<String>,
    done_at: Instant,
}

struct State {
    is_closed: bool,
    next_request: u64,
    replies: Vec<Reply>,
    /// Уведомления; номер первого — `first_notice`.
    notices: Vec<Arc<String>>,
    first_notice: usize,
    /// Поток, который получает уведомления.
    primary: Option<u64>,
    /// Потоки, которые лишь держат соединение.
    shadows: Vec<u64>,
    next_stream: u64,
    /// Сколько ответов ещё пишется в сеть.
    writing: usize,
    last_event: Instant,
}

pub struct Session {
    pub id: String,
    state: Mutex<State>,
    changed: Condvar,
    replies: Arc<Mutex<Replies>>,
}

fn lock_of<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(error) => error.into_inner(),
    }
}

fn wait_on<'a, T>(
    condvar: &Condvar,
    guard: MutexGuard<'a, T>,
    time: Duration,
) -> MutexGuard<'a, T> {
    match condvar.wait_timeout(guard, time) {
        Ok((guard, _)) => guard,
        Err(error) => error.into_inner().0,
    }
}

impl EventId {
    pub fn read(text: &str) -> Option<EventId> {
        let (index, request) = match text.split_once('/') {
            Some((index, request)) => (index, Some(request.parse::<u64>().ok()?)),
            None => (text, None),
        };
        Some(EventId {
            index: index.parse::<usize>().ok()?,
            request,
        })
    }
}

impl State {
    fn new() -> State {
        State {
            is_closed: false,
            next_request: 0,
            replies: Vec::new(),
            notices: Vec::new(),
            first_notice: 0,
            primary: None,
            shadows: Vec::new(),
            next_stream: 0,
            writing: 0,
            last_event: Instant::now(),
        }
    }

    /// Приводит список ответов к тому, что осталось в `kept`, и к пределу сессии.
    /// Незаконченные не выбрасываются: их кто-то ждёт.
    fn forget_old(&mut self, kept: &mut Replies) {
        self.replies.retain(|reply| match reply.kept {
            Some(place) => kept.texts.contains_key(&place),
            None => true,
        });
        let mut done = 0;
        for reply in &self.replies {
            done += usize::from(reply.kept.is_some());
        }
        while done > KEPT_REPLIES {
            if let Some(at) = self.replies.iter().position(|r| r.kept.is_some()) {
                if let Some(place) = self.replies.remove(at).kept {
                    kept.remove(place);
                }
            }
            done -= 1;
        }
    }

    fn drop_replies(&mut self, kept: &mut Replies) {
        for reply in std::mem::take(&mut self.replies) {
            if let Some(place) = reply.kept {
                kept.remove(place);
            }
        }
    }

    fn reply(&mut self, number: u64) -> Option<&mut Reply> {
        self.replies.iter_mut().find(|reply| reply.number == number)
    }

    fn new_stream(&mut self) -> u64 {
        self.next_stream += 1;
        self.next_stream
    }
}

impl Replies {
    fn new(limits: ReplyLimits) -> Replies {
        Replies {
            texts: BTreeMap::new(),
            next: 0,
            bytes: 0,
            limits,
        }
    }

    /// Запоминает ответ и возвращает его место. При нехватке уходят самые старые, но не он:
    /// его может ждать поток, который забрал повтор.
    fn add(&mut self, text: &Arc<String>) -> u64 {
        self.forget_expired();
        self.bytes += text.len();
        while self.bytes > self.limits.bytes {
            let Some(oldest) = self.texts.keys().next().copied() else {
                break;
            };
            self.remove(oldest);
        }
        let place = self.next;
        self.next += 1;
        self.texts.insert(
            place,
            Kept {
                text: text.clone(),
                done_at: Instant::now(),
            },
        );
        place
    }

    fn remove(&mut self, place: u64) {
        if let Some(kept) = self.texts.remove(&place) {
            self.bytes -= kept.text.len();
        }
    }

    fn forget_expired(&mut self) {
        loop {
            let oldest = match self.texts.iter().next() {
                Some((place, kept)) if kept.done_at.elapsed() >= self.limits.time => *place,
                _ => return,
            };
            self.remove(oldest);
        }
    }
}

impl Session {
    fn new(id: String, replies: Arc<Mutex<Replies>>) -> Session {
        Session {
            id,
            state: Mutex::new(State::new()),
            changed: Condvar::new(),
            replies,
        }
    }

    /// Начинает ответ на запрос: его номер и поток, который его отдаст.
    pub fn begin(&self) -> (u64, u64) {
        let mut state = lock_of(&self.state);
        state.last_event = Instant::now();
        let number = state.next_request;
        state.next_request += 1;
        let owner = state.new_stream();
        state.replies.push(Reply {
            number,
            owner,
            kept: None,
        });
        state.writing += 1;
        (number, owner)
    }

    /// Запоминает готовый ответ. `false` — отдавать его уже не этому потоку.
    pub fn complete(&self, number: u64, owner: u64, text: &Arc<String>) -> bool {
        let mut state = lock_of(&self.state);
        state.last_event = Instant::now();
        // Закрытую сессию никто не продолжит, хранить её ответ незачем.
        let is_closed = state.is_closed;
        let is_mine = match state.reply(number) {
            Some(reply) if !is_closed => {
                let mut kept = lock_of(&self.replies);
                reply.kept = Some(kept.add(text));
                let is_mine = reply.owner == owner;
                state.forget_old(&mut kept);
                is_mine
            }
            _ => false,
        };
        self.changed.notify_all();
        is_mine
    }

    /// Исходный поток дописал ответ или потерял клиента.
    pub fn end_writing(&self) {
        let mut state = lock_of(&self.state);
        state.writing = state.writing.saturating_sub(1);
        self.changed.notify_all();
    }

    /// Передаёт ответ новому потоку: клиент потерял соединение и просит продолжить.
    /// `None` — такого ответа нет или он уже забыт.
    pub fn take_over(&self, number: u64) -> Option<u64> {
        let mut state = lock_of(&self.state);
        {
            let mut kept = lock_of(&self.replies);
            kept.forget_expired();
            state.forget_old(&mut kept);
        }
        state.last_event = Instant::now();
        let owner = state.new_stream();
        state.reply(number)?.owner = owner;
        self.changed.notify_all();
        Some(owner)
    }

    /// Ждёт переданный ответ.
    pub fn wait_reply(&self, number: u64, owner: u64, time: Duration) -> Turn {
        let mut state = lock_of(&self.state);
        let mut has_waited = false;
        loop {
            if state.is_closed {
                return Turn::End;
            }
            match state.reply(number) {
                Some(reply) if reply.owner == owner => {
                    if let Some(place) = reply.kept {
                        return match lock_of(&self.replies).texts.get(&place) {
                            Some(kept) => Turn::Message(1, kept.text.clone()),
                            None => Turn::End,
                        };
                    }
                }
                _ => return Turn::End,
            }
            if has_waited {
                return Turn::Nothing;
            }
            state = wait_on(&self.changed, state, time);
            has_waited = true;
        }
    }

    /// Открывает поток уведомлений. Пока жив прежний, новый только держит соединение:
    /// иначе два клиента одной сессии вечно вытесняли бы друг друга.
    /// Второе значение — номер, с которого отдавать накопленное.
    pub fn listen(&self, last: Option<usize>) -> Result<(u64, usize), String> {
        let mut state = lock_of(&self.state);
        state.last_event = Instant::now();
        let stream = state.new_stream();
        let end = state.first_notice + state.notices.len();
        if state.primary.is_some() {
            if state.shadows.len() >= MOST_SHADOWS {
                state.shadows.remove(0);
                self.changed.notify_all();
            }
            state.shadows.push(stream);
            return Ok((stream, end));
        }
        let from = last.unwrap_or(0).max(state.first_notice);
        if from > end {
            return Err(format!("неизвестный номер события {from}"));
        }
        state.primary = Some(stream);
        Ok((stream, from))
    }

    /// Ждёт уведомление номер `index`.
    pub fn wait_notice(&self, stream: u64, index: usize, time: Duration) -> Turn {
        let mut state = lock_of(&self.state);
        let mut has_waited = false;
        loop {
            let is_primary = state.primary == Some(stream);
            if state.is_closed || (!is_primary && !state.shadows.contains(&stream)) {
                return Turn::End;
            }
            if is_primary {
                // Отставший поток продолжает с самого старого из сохранённых.
                let index = index.max(state.first_notice);
                if let Some(text) = state.notices.get(index - state.first_notice) {
                    return Turn::Message(index, text.clone());
                }
            }
            if has_waited {
                return Turn::Nothing;
            }
            state = wait_on(&self.changed, state, time);
            has_waited = true;
        }
    }

    /// Поток уведомлений закончился или его надо закончить.
    pub fn leave(&self, stream: u64) {
        let mut state = lock_of(&self.state);
        if state.primary == Some(stream) {
            state.primary = None;
        }
        state.shadows.retain(|shadow| *shadow != stream);
        self.changed.notify_all();
    }

    fn notify(&self, text: &Arc<String>) {
        let mut state = lock_of(&self.state);
        if state.notices.len() >= KEPT_NOTICES {
            state.notices.remove(0);
            state.first_notice += 1;
        }
        state.notices.push(text.clone());
        self.changed.notify_all();
    }

    /// Продлевает жизнь сессии.
    pub fn touch(&self) {
        lock_of(&self.state).last_event = Instant::now();
    }

    /// Ждёт, пока начатые ответы уйдут клиентам.
    fn drain(&self, time: Duration) -> bool {
        let started = Instant::now();
        let mut state = lock_of(&self.state);
        while state.writing > 0 {
            let left = time.saturating_sub(started.elapsed());
            if left.is_zero() {
                return false;
            }
            state = wait_on(&self.changed, state, left);
        }
        true
    }

    fn close(&self) {
        let mut state = lock_of(&self.state);
        state.is_closed = true;
        state.drop_replies(&mut lock_of(&self.replies));
        self.changed.notify_all();
    }

    fn is_idle(&self, time: Duration) -> bool {
        let state = lock_of(&self.state);
        state.writing == 0 && state.last_event.elapsed() >= time
    }

    /// Забывает всё, кроме номера: потоки кончаются, счёт запросов начинается заново.
    fn restart(&self) {
        let mut state = lock_of(&self.state);
        // Потоки узнают о конце по тому, что их больше нет в списках.
        let next_stream = state.next_stream;
        state.drop_replies(&mut lock_of(&self.replies));
        *state = State::new();
        state.next_stream = next_stream;
        self.changed.notify_all();
    }
}

struct Entry {
    session: Arc<Session>,
    /// Место в очереди на вытеснение: меньше — дольше без дела.
    order: u64,
    last_used: Instant,
    bytes: usize,
    /// Переживёт ли сессия бездействие.
    is_saved: bool,
}

#[derive(Default)]
struct Records {
    entries: BTreeMap<String, Entry>,
    queue: BTreeMap<u64, String>,
    next_order: u64,
    saved: usize,
    stats: Stats,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Stats {
    pub saved: usize,
    pub bytes: usize,
    pub loads: u64,
    pub expired: u64,
    pub evicted: u64,
    pub oversized: u64,
}

pub struct Sessions {
    records: Mutex<Records>,
    settings: Settings,
    replies: Arc<Mutex<Replies>>,
}

impl Records {
    fn save(&mut self, id: &str) {
        self.next_order += 1;
        let order = self.next_order;
        if let Some(entry) = self.entries.get_mut(id) {
            if entry.is_saved {
                self.queue.remove(&entry.order);
                self.queue.insert(order, id.to_string());
            }
            entry.order = order;
            entry.last_used = Instant::now();
        }
    }

    /// Убирает сохранённый `initialize`; живая сессия остаётся до первого простоя.
    fn unsave(&mut self, id: &str) {
        if let Some(entry) = self.entries.get_mut(id) {
            if entry.is_saved {
                entry.is_saved = false;
                self.queue.remove(&entry.order);
                self.saved -= 1;
                self.stats.bytes -= entry.bytes;
            }
        }
    }

    fn remove(&mut self, id: &str) -> Option<Arc<Session>> {
        self.unsave(id);
        let entry = self.entries.remove(id)?;
        Some(entry.session)
    }
}

impl Sessions {
    /// # Ошибки
    ///
    /// Настройки противоречат друг другу.
    pub fn new(settings: Settings) -> Result<Sessions, String> {
        Sessions::with_limits(settings, STANDARD)
    }

    /// То же со своими пределами для отданных ответов.
    pub fn with_limits(settings: Settings, limits: ReplyLimits) -> Result<Sessions, String> {
        let is_valid = settings.idle_sec > 0
            && settings.retention_sec >= settings.idle_sec
            && settings.cleanup_sec > 0
            && settings.max_saved > 0;
        if !is_valid {
            return Err(
                "[mcp.sessions] requires positive idle_sec, cleanup_sec and max_saved, and \
                 retention_sec >= idle_sec"
                    .to_string(),
            );
        }
        Ok(Sessions {
            records: Mutex::new(Records::default()),
            settings,
            replies: Arc::new(Mutex::new(Replies::new(limits))),
        })
    }

    /// Забывает отданные ответы, срок которых вышел. Возвращает, сколько байт занимают
    /// остальные.
    pub fn forget_replies(&self) -> usize {
        let mut replies = lock_of(&self.replies);
        replies.forget_expired();
        replies.bytes
    }

    /// Простояла ли сессия дольше `idle_sec`: тогда её потоки уведомлений закрываются.
    pub fn is_idle(&self, session: &Session) -> bool {
        session.is_idle(Duration::from_secs(u64::from(self.settings.idle_sec)))
    }

    /// Создаёт сессию; `bytes` — размер её `initialize`. Второе значение — сессии, о
    /// которых пора забыть.
    pub fn create(&self, bytes: usize) -> io::Result<(Arc<Session>, Vec<String>)> {
        let id = new_id()?;
        let session = Arc::new(Session::new(id.clone(), self.replies.clone()));
        let mut records = lock_of(&self.records);
        let mut forgotten = self.forget_expired(&mut records);
        let is_saved = bytes <= MOST_HANDSHAKE;
        if is_saved {
            while records.saved >= self.settings.max_saved
                || records.stats.bytes + bytes > MOST_SAVED
            {
                let Some(oldest) = records.queue.values().next().cloned() else {
                    break;
                };
                records.unsave(oldest.as_str());
                records.stats.evicted += 1;
                forgotten.push(oldest);
            }
            records.saved += 1;
            records.stats.bytes += bytes;
        } else {
            records.stats.oversized += 1;
        }
        records.next_order += 1;
        let order = records.next_order;
        if is_saved {
            records.queue.insert(order, id.clone());
        }
        let entry = Entry {
            session: session.clone(),
            order,
            last_used: Instant::now(),
            bytes,
            is_saved,
        };
        records.entries.insert(id, entry);
        Ok((session, forgotten))
    }

    /// Сессия по номеру. Простоявшая дольше `idle_sec` начинается заново под ним же, а
    /// если её `initialize` не сохранён — кончается.
    pub fn find(&self, id: &str) -> Option<Arc<Session>> {
        let mut records = lock_of(&self.records);
        let entry = records.entries.get(id)?;
        let (session, is_saved) = (entry.session.clone(), entry.is_saved);
        if self.is_idle(&session) {
            if !is_saved {
                records.remove(id);
                session.close();
                return None;
            }
            session.restart();
            records.stats.loads += 1;
        }
        Some(session)
    }

    /// Запрос этой сессии удался: она живёт дальше.
    pub fn touch(&self, session: &Session) {
        lock_of(&self.records).save(session.id.as_str());
        session.touch();
    }

    /// Закрывает сессию, дав начатым ответам до двух секунд. `false` — не дождались.
    pub fn close(&self, id: &str) -> bool {
        let session = match lock_of(&self.records).entries.get(id) {
            Some(entry) => entry.session.clone(),
            None => return true,
        };
        let is_drained = session.drain(Duration::from_secs(2));
        lock_of(&self.records).remove(id);
        session.close();
        is_drained
    }

    /// Убирает просроченные сессии и возвращает их номера.
    pub fn clean(&self) -> Vec<String> {
        let mut records = lock_of(&self.records);
        let mut dead = Vec::new();
        for (id, entry) in &records.entries {
            if !entry.is_saved && self.is_idle(&entry.session) {
                dead.push(id.clone());
            }
        }
        for id in &dead {
            if let Some(session) = records.remove(id.as_str()) {
                session.close();
            }
        }
        self.forget_expired(&mut records)
    }

    /// Убирает сохранённые сессии, срок которых вышел. Смотрит их от самой давней и
    /// останавливается на первой живой: клиент, который открывает сессию на каждый вызов,
    /// накопит их десятки тысяч.
    fn forget_expired(&self, records: &mut Records) -> Vec<String> {
        let retention = Duration::from_secs(u64::from(self.settings.retention_sec));
        let mut forgotten = Vec::new();
        loop {
            let Some(oldest) = records.queue.values().next().cloned() else {
                break;
            };
            let is_expired = match records.entries.get(oldest.as_str()) {
                Some(entry) => entry.last_used.elapsed() >= retention,
                None => false,
            };
            if !is_expired {
                break;
            }
            records.stats.expired += 1;
            if let Some(session) = records.remove(oldest.as_str()) {
                session.close();
            }
            forgotten.push(oldest);
        }
        forgotten
    }

    /// Рассылает уведомление всем живым сессиям.
    pub fn notify(&self, text: &str) {
        let mut live = Vec::new();
        for entry in lock_of(&self.records).entries.values() {
            live.push(entry.session.clone());
        }
        let text = Arc::new(text.to_string());
        for session in live {
            if !self.is_idle(&session) {
                session.notify(&text);
            }
        }
    }

    pub fn stats(&self) -> Stats {
        let records = lock_of(&self.records);
        Stats {
            saved: records.saved,
            ..records.stats
        }
    }
}

/// Случайный номер в записи UUID версии 4. Угадать его нельзя: по номеру сервер узнаёт
/// клиента.
fn new_id() -> io::Result<String> {
    let mut bytes = [0u8; 16];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let mut out = String::new();
    for (at, byte) in bytes.iter().enumerate() {
        if at == 4 || at == 6 || at == 8 || at == 10 {
            out.push('-');
        }
        out.push_str(format!("{byte:02x}").as_str());
    }
    Ok(out)
}
