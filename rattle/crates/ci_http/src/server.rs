//! Сервер: приём соединений и по потоку на каждое.

use crate::error::HttpError;
use crate::exchange::Exchange;
use crate::message::Request;
use std::collections::VecDeque;
use std::io;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

/// Сколько новое соединение ждёт места, прежде чем получить отказ.
const SLOT_TIME: Duration = Duration::from_secs(1);
/// Пауза после ошибки приёма: обычно кончились дескрипторы.
const ACCEPT_PAUSE: Duration = Duration::from_millis(100);
/// Сколько соединений, получивших отказ, остаются открытыми, чтобы клиент успел его прочитать.
const MOST_REFUSED: usize = 64;

#[derive(Clone, Copy)]
pub struct Config {
    /// Соединений одновременно. Ждущий поток событий тоже занимает место.
    pub max_connections: usize,
    /// Байтов в стартовой строке и заголовках вместе.
    pub max_head: usize,
    /// Срок на стартовую строку и заголовки.
    pub head_time: Duration,
    /// Срок на всё тело запроса.
    pub body_time: Duration,
    /// Срок на запись каждых 64 КиБ ответа.
    pub write_time: Duration,
    /// Сколько соединение живёт без запросов.
    pub idle_time: Duration,
    /// Сколько `run` ждёт соединения после остановки.
    pub stop_time: Duration,
    /// Стек потока, в котором работает обработчик.
    pub stack_size: usize,
    /// Куда сообщать об ошибках сервера и обработчиков.
    pub log: fn(&str),
}

fn ignore_log(_text: &str) {}

impl Config {
    pub fn new() -> Config {
        Config {
            max_connections: 256,
            max_head: 64 * 1024,
            head_time: Duration::from_secs(30),
            body_time: Duration::from_secs(60),
            write_time: Duration::from_secs(30),
            idle_time: Duration::from_secs(75),
            stop_time: Duration::from_secs(5),
            stack_size: 8 * 1024 * 1024,
            log: ignore_log,
        }
    }
}

/// Обработчик запроса. Отвечает через `Exchange`; если он вернул ошибку, ничего не
/// отправив, сервер сам ответит подходящим статусом.
pub type Handler<S> = fn(&S, &Request, &mut Exchange) -> Result<(), HttpError>;

struct Shared {
    address: SocketAddr,
    is_stopping: AtomicBool,
    /// Новому соединению не хватает места: одному из ждущих пора закрыться.
    needs_slot: AtomicBool,
    slots: Mutex<Slots>,
    freed: Condvar,
}

/// Места соединений.
struct Slots {
    taken: usize,
    /// Прошлому соединению места не нашлось: пока ни одно не освободилось, новые не ждут,
    /// иначе отказы шли бы по одному в секунду.
    is_full: bool,
}

/// Останавливает сервер из любого потока.
#[derive(Clone)]
pub struct Stopper {
    shared: Arc<Shared>,
}

impl Stopper {
    /// Просит сервер остановиться. Начатые запросы дорабатывают, новых он не берёт.
    pub fn stop(&self) {
        self.shared.is_stopping.store(true, Ordering::SeqCst);
        // `accept` ждёт без срока: будим его собственным соединением.
        let mut address = self.shared.address;
        if address.ip().is_unspecified() {
            address.set_ip(match address.ip() {
                IpAddr::V4(_) => IpAddr::V4(Ipv4Addr::LOCALHOST),
                IpAddr::V6(_) => IpAddr::V6(Ipv6Addr::LOCALHOST),
            });
        }
        let _ = TcpStream::connect_timeout(&address, Duration::from_secs(1));
    }

    pub fn is_stopping(&self) -> bool {
        self.shared.is_stopping.load(Ordering::SeqCst)
    }

    /// Пора ли закрыться соединению без запроса. Нехватку места снимает одно из них.
    pub(crate) fn should_close_idle(&self) -> bool {
        self.is_stopping() || self.shared.needs_slot.swap(false, Ordering::SeqCst)
    }

    /// Занимает место для соединения; если их нет, немного ждёт.
    fn take_slot(&self, most: usize) -> bool {
        let mut slots = match self.shared.slots.lock() {
            Ok(slots) => slots,
            Err(error) => error.into_inner(),
        };
        if slots.taken >= most {
            self.shared.needs_slot.store(true, Ordering::SeqCst);
            if slots.is_full {
                return false;
            }
            let waited = self
                .shared
                .freed
                .wait_timeout_while(slots, SLOT_TIME, |slots| slots.taken >= most);
            slots = match waited {
                Ok((slots, _)) => slots,
                Err(error) => error.into_inner().0,
            };
        }
        if slots.taken >= most {
            slots.is_full = true;
            return false;
        }
        self.shared.needs_slot.store(false, Ordering::SeqCst);
        slots.taken += 1;
        true
    }

    fn free_slot(&self) {
        let mut slots = match self.shared.slots.lock() {
            Ok(slots) => slots,
            Err(error) => error.into_inner(),
        };
        slots.taken = slots.taken.saturating_sub(1);
        slots.is_full = false;
        self.shared.freed.notify_all();
    }

    /// Ждёт, пока закроются все соединения; возвращает, сколько осталось.
    fn wait_empty(&self, time: Duration) -> usize {
        let slots = match self.shared.slots.lock() {
            Ok(slots) => slots,
            Err(error) => error.into_inner(),
        };
        match self
            .shared
            .freed
            .wait_timeout_while(slots, time, |slots| slots.taken > 0)
        {
            Ok((slots, _)) => slots.taken,
            Err(error) => error.into_inner().0.taken,
        }
    }
}

pub struct Server {
    listener: TcpListener,
    config: Config,
    stopper: Stopper,
}

impl Server {
    /// Занимает порт. Порт 0 выберет система, узнать его можно через `address`.
    pub fn bind(address: SocketAddr, config: Config) -> io::Result<Server> {
        Server::new(TcpListener::bind(address)?, config)
    }

    /// Сервер на уже занятом порту.
    pub fn new(listener: TcpListener, config: Config) -> io::Result<Server> {
        let shared = Shared {
            address: listener.local_addr()?,
            is_stopping: AtomicBool::new(false),
            needs_slot: AtomicBool::new(false),
            slots: Mutex::new(Slots {
                taken: 0,
                is_full: false,
            }),
            freed: Condvar::new(),
        };
        Ok(Server {
            listener,
            config,
            stopper: Stopper {
                shared: Arc::new(shared),
            },
        })
    }

    pub fn address(&self) -> SocketAddr {
        self.stopper.shared.address
    }

    pub fn stopper(&self) -> Stopper {
        self.stopper.clone()
    }

    /// Обслуживает соединения, пока не вызван `Stopper::stop`. Возвращает, сколько
    /// соединений не успело закрыться за `stop_time`.
    pub fn run<S: Send + Sync + 'static>(self, state: Arc<S>, handler: Handler<S>) -> usize {
        let mut refused = VecDeque::new();
        while !self.stopper.is_stopping() {
            let (stream, peer) = match self.listener.accept() {
                Ok(accepted) => accepted,
                Err(error) => {
                    if !is_peer_fault(&error) {
                        (self.config.log)(format!("accept: {}", error).as_str());
                        thread::sleep(ACCEPT_PAUSE);
                    }
                    continue;
                }
            };
            if self.stopper.is_stopping() {
                break;
            }
            if !self.stopper.take_slot(self.config.max_connections) {
                (self.config.log)("слишком много соединений");
                refuse_busy(stream, &mut refused);
                continue;
            }
            self.start(stream, peer, Arc::clone(&state), handler);
        }
        drop(self.listener);
        drop(refused);
        self.stopper.wait_empty(self.config.stop_time)
    }

    /// Обслуживает соединение в новом потоке.
    fn start<S: Send + Sync + 'static>(
        &self,
        stream: TcpStream,
        peer: SocketAddr,
        state: Arc<S>,
        handler: Handler<S>,
    ) {
        let config = self.config;
        let stopper = self.stopper.clone();
        let work = move || {
            let exchange = Exchange::new(stream, peer, config, stopper.clone());
            serve(exchange, config.log, &*state, handler);
            stopper.free_slot();
        };
        let builder = thread::Builder::new()
            .name("http".to_string())
            .stack_size(config.stack_size);
        if let Err(error) = builder.spawn(work) {
            self.stopper.free_slot();
            (config.log)(format!("не удалось создать поток: {}", error).as_str());
            thread::sleep(ACCEPT_PAUSE);
        }
    }
}

/// Клиент оборвал соединение раньше, чем его приняли: сервер ни при чём.
fn is_peer_fault(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::ConnectionAborted
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionRefused
            | io::ErrorKind::Interrupted
    )
}

/// Отказ без чтения запроса. Пишет поток приёма, поэтому ждать здесь нельзя.
///
/// Закрытое с непрочитанным запросом соединение сбрасывается, и ответ у клиента пропадает.
/// Поэтому закрывается оно не сразу, а когда отказ получат ещё `MOST_REFUSED` клиентов.
fn refuse_busy(mut stream: TcpStream, refused: &mut VecDeque<TcpStream>) {
    if stream.set_nonblocking(true).is_err() {
        return;
    }
    let answer =
        "HTTP/1.1 503 Service Unavailable\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
    let _ = stream.write(answer.as_bytes());
    let _ = stream.shutdown(Shutdown::Write);
    refused.push_back(stream);
    if refused.len() > MOST_REFUSED {
        if let Some(mut oldest) = refused.pop_front() {
            let mut piece = [0u8; 16 * 1024];
            let _ = oldest.read(&mut piece);
        }
    }
}

fn serve<S>(mut exchange: Exchange, log: fn(&str), state: &S, handler: Handler<S>) {
    let mut is_first = true;
    loop {
        let request = match exchange.next_request(is_first) {
            Ok(Some(request)) => request,
            Ok(None) => return,
            Err(error) => {
                if error != HttpError::Closed {
                    log(format!("запрос отклонён: {}", error).as_str());
                }
                exchange.complete(Err(error));
                return;
            }
        };
        is_first = false;
        let result = handler(state, &request, &mut exchange);
        if let Err(error) = &result {
            log(format!("{} {}: {}", request.method, request.path, error).as_str());
        }
        if !exchange.complete(result) {
            return;
        }
    }
}
