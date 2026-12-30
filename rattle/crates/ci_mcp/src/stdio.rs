//! Один клиент по stdio: одно сообщение на строку.
//!
//! Вызовы инструментов идут каждый в своём потоке, поэтому долгий вызов не задерживает
//! остальные сообщения, а ответы приходят в порядке готовности. Вызовы сверх `MOST_CALLS` ждут
//! в очереди, а чтение идёт дальше: `ping` и уведомления от них не зависят.

use crate::input::{self, Line};
use crate::protocol::{self, Conversation, ToolCall, Work};
use crate::tools::Tools;
use std::collections::VecDeque;
use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;

/// Больше вызовов сразу не выполняется: следующие ждут в очереди.
const MOST_CALLS: usize = 32;
/// Когда очередь заполнена, ждёт и чтение: иначе память росла бы без предела.
const MOST_WAITING: usize = 256;
const MOST_WAITING_BYTES: usize = 64 * 1024 * 1024;
/// Слова оригинала: по ним узнают такой запуск.
const NOT_STARTED: &str = "MCP serve error: connection closed: initialize request";

/// Куда пишутся ответы. Строка уходит целиком: её пишет один поток за раз.
pub struct Output {
    /// Клиент закрыл свой конец.
    is_closed: AtomicBool,
    /// Клиент прошёл `initialize`, и ему можно слать уведомления.
    is_ready: AtomicBool,
}

impl Default for Output {
    fn default() -> Output {
        Output::new()
    }
}

impl Output {
    pub fn new() -> Output {
        Output {
            is_closed: AtomicBool::new(false),
            is_ready: AtomicBool::new(false),
        }
    }

    pub fn send(&self, mut text: String) {
        text.push('\n');
        let mut out = io::stdout().lock();
        if out.write_all(text.as_bytes()).is_err() || out.flush().is_err() {
            self.is_closed.store(true, Ordering::Relaxed);
        }
    }

    pub fn notify(&self, text: String) {
        if self.is_ready.load(Ordering::Relaxed) {
            self.send(text);
        }
    }
}

/// Вызовы, которые выполняются, и те, которым не хватило места.
struct Queue {
    turns: Mutex<Turns>,
    changed: Condvar,
}

struct Turns {
    running: usize,
    /// Вызов и длина его строки. Пока здесь кто-то есть, заняты все места.
    waiting: VecDeque<(ToolCall, usize)>,
    bytes: usize,
}

impl Queue {
    fn new() -> Queue {
        Queue {
            turns: Mutex::new(Turns {
                running: 0,
                waiting: VecDeque::new(),
                bytes: 0,
            }),
            changed: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Turns> {
        match self.turns.lock() {
            Ok(guard) => guard,
            Err(error) => error.into_inner(),
        }
    }

    /// Возвращает вызов, если место для него есть, иначе ставит его в очередь.
    fn enter(&self, call: ToolCall, size: usize) -> Option<ToolCall> {
        let mut turns = self.lock();
        loop {
            if turns.running < MOST_CALLS {
                turns.running += 1;
                return Some(call);
            }
            let is_fitting = turns.bytes.saturating_add(size) <= MOST_WAITING_BYTES;
            if turns.waiting.is_empty() || (is_fitting && turns.waiting.len() < MOST_WAITING) {
                turns.bytes = turns.bytes.saturating_add(size);
                turns.waiting.push_back((call, size));
                return None;
            }
            turns = match self.changed.wait(turns) {
                Ok(guard) => guard,
                Err(error) => error.into_inner(),
            };
        }
    }

    /// Следующий вызов тому, кто закончил свой; `None` — место освободилось.
    fn next(&self, is_closed: bool) -> Option<ToolCall> {
        let mut turns = self.lock();
        if is_closed {
            // Ответы читать некому.
            turns.waiting.clear();
            turns.bytes = 0;
        }
        let next = match turns.waiting.pop_front() {
            Some((call, size)) => {
                turns.bytes = turns.bytes.saturating_sub(size);
                Some(call)
            }
            None => {
                turns.running = turns.running.saturating_sub(1);
                None
            }
        };
        self.changed.notify_all();
        next
    }
}

/// Отвечает, пока клиент не закроет stdin или stdout.
///
/// # Ошибки
///
/// stdin не читается или закончился раньше, чем клиент начал разговор.
pub fn run(tools: &Arc<Tools>, output: &Arc<Output>) -> Result<(), String> {
    let mut conversation = Conversation::new();
    let mut lines = io::stdin().lock();
    let queue = Arc::new(Queue::new());
    let mut calls: Vec<JoinHandle<()>> = Vec::new();
    let mut outcome = Ok(());
    while !output.is_closed.load(Ordering::Relaxed) {
        let mut size = 0;
        let work = match input::read_line(&mut lines) {
            Ok(Line::End) => {
                // Клиент ушёл, не начав разговора: скорее всего, он запущен неправильно.
                if !conversation.is_started() {
                    outcome = Err(NOT_STARTED.to_string());
                }
                break;
            }
            Ok(Line::TooLong) => Work::Answer(protocol::too_long()),
            Ok(Line::Bytes(bytes)) => {
                size = bytes.len();
                conversation.handle(tools, bytes.as_slice())
            }
            Err(error) => {
                outcome = Err(format!("stdin: {error}"));
                break;
            }
        };
        output
            .is_ready
            .store(conversation.is_initialized(), Ordering::Relaxed);
        match work {
            Work::Nothing => {}
            Work::Answer(text) => output.send(text),
            Work::Call(call) => {
                if let Some(call) = queue.enter(call, size) {
                    start(tools, output, &queue, call, &mut calls);
                }
            }
        }
    }
    // Поток заканчивается, когда в очереди никого не осталось.
    for call in calls {
        let _ = call.join();
    }
    outcome
}

fn start(
    tools: &Arc<Tools>,
    output: &Arc<Output>,
    queue: &Arc<Queue>,
    call: ToolCall,
    calls: &mut Vec<JoinHandle<()>>,
) {
    calls.retain(|call| !call.is_finished());
    let (own_tools, own_output, own_call) = (tools.clone(), output.clone(), call.clone());
    let own_queue = queue.clone();
    let spawned = std::thread::Builder::new()
        .name("call".to_string())
        .spawn(move || work(&own_tools, &own_output, &own_queue, own_call));
    match spawned {
        Ok(thread) => calls.push(thread),
        // Потока не дали: отвечает этот.
        Err(_) => work(tools, output, queue, call),
    }
}

/// Отвечает на вызов, а потом на тех, кто ждёт места.
fn work(tools: &Arc<Tools>, output: &Output, queue: &Queue, call: ToolCall) {
    let mut next = Some(call);
    while let Some(call) = next {
        answer(tools, output, &call);
        next = queue.next(output.is_closed.load(Ordering::Relaxed));
    }
}

fn answer(tools: &Arc<Tools>, output: &Output, call: &ToolCall) {
    // Сессии у stdio нет, поэтому и повторы здесь не отсеиваются.
    let outcome = tools.call(call.name.as_str(), call.arguments.as_ref(), None);
    output.send(protocol::call_answer(call, outcome));
}
