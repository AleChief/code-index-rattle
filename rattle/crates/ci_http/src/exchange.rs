//! Обмен запросами и ответами на одном соединении.

use crate::error::{HttpError, bad, refused};
use crate::head::{parse_request, starts_with_method};
use crate::headers::{Headers, framing};
use crate::message::{Request, Response, date_now, has_body, push_header, push_headers, reason};
use crate::server::{Config, Stopper};
use crate::sse::Event;
use crate::wire::{Body, Deadline, Probe, Wire};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

/// Как часто ждущее соединение проверяет, не пора ли закрываться.
const IDLE_STEP: Duration = Duration::from_millis(250);
/// Столько нового запроса ждут и тогда, когда мест для других соединений нет.
const HEAD_GRACE: Duration = Duration::from_secs(2);
/// Непрочитанное тело до такой длины дочитывается, с большим соединение закрывается.
const DRAIN_LIMIT: usize = 64 * 1024;
/// Срок на дочитывание тела.
const DRAIN_TIME: Duration = Duration::from_secs(2);

/// Что уже отправлено в ответ на текущий запрос.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Stage {
    Nothing,
    /// Начат поток; `is_chunked` — куски с размерами, иначе конец потока — закрытие.
    Stream {
        is_chunked: bool,
    },
    Done,
}

/// Обмен по текущему запросу: через него обработчик читает тело и отвечает.
pub struct Exchange {
    wire: Wire,
    peer: SocketAddr,
    config: Config,
    stopper: Stopper,
    body: Body,
    stage: Stage,
    /// Запрос `HEAD`: заголовки ответа идут без тела.
    is_head: bool,
    /// Младшая цифра версии HTTP/1.x у клиента.
    minor: u8,
    /// Клиент ждёт `100 Continue`, прежде чем слать тело.
    is_waiting: bool,
    keeps_alive: bool,
}

impl Exchange {
    pub(crate) fn new(
        stream: TcpStream,
        peer: SocketAddr,
        config: Config,
        stopper: Stopper,
    ) -> Exchange {
        Exchange {
            wire: Wire::new(stream),
            peer,
            config,
            stopper,
            body: Body::new(None),
            stage: Stage::Done,
            is_head: false,
            minor: 1,
            is_waiting: false,
            keeps_alive: true,
        }
    }

    // ---- Для обработчика

    /// Всё тело запроса. Если оно длиннее `limit` байтов, возвращает `TooLarge`,
    /// по возможности не читая.
    pub fn read_body(&mut self, limit: usize) -> Result<Vec<u8>, HttpError> {
        if self
            .body
            .declared()
            .is_none_or(|length| length <= limit as u64)
        {
            self.invite_body()?;
        }
        let deadline = Deadline::after(self.config.body_time);
        self.body.read_all(&mut self.wire, limit, deadline)
    }

    /// Очередная часть тела, не длиннее 16 КиБ; пустая — тело кончилось.
    pub fn read_piece(&mut self) -> Result<Vec<u8>, HttpError> {
        self.invite_body()?;
        let deadline = Deadline::after(self.config.body_time);
        self.body.read_piece(&mut self.wire, 16 * 1024, deadline)
    }

    /// Разрешает клиенту слать тело, если он об этом спросил.
    fn invite_body(&mut self) -> Result<(), HttpError> {
        if !self.is_waiting {
            return Ok(());
        }
        if self.stage != Stage::Nothing {
            return Err(HttpError::Usage(
                "ответ уже отправлен, тела не будет".to_string(),
            ));
        }
        self.is_waiting = false;
        if !self.wire.unread().is_empty() {
            // Клиент не стал ждать: тело уже идёт.
            return Ok(());
        }
        self.write(b"HTTP/1.1 100 Continue\r\n\r\n")
    }

    /// Отправляет ответ целиком.
    pub fn respond(&mut self, response: &Response) -> Result<(), HttpError> {
        let mut out = self.open_response(response.status, &response.headers)?;
        if has_body(response.status) {
            push_header(
                &mut out,
                "content-length",
                response.body.len().to_string().as_str(),
            );
        }
        self.close_head(&mut out);
        if has_body(response.status) && !self.is_head {
            out.extend_from_slice(response.body.as_slice());
        }
        self.stage = Stage::Done;
        self.write(out.as_slice())
    }

    /// Начинает ответ, тело которого идёт частями: дальше `send`, в конце `finish`.
    pub fn start_stream(&mut self, status: u16, headers: &Headers) -> Result<(), HttpError> {
        let mut out = self.open_response(status, headers)?;
        let is_chunked = self.minor > 0;
        if !has_body(status) {
            return Err(HttpError::Usage(format!("у ответа {} нет тела", status)));
        }
        if is_chunked {
            push_header(&mut out, "transfer-encoding", "chunked");
        } else {
            // HTTP/1.0 не знает кусков: конец тела — закрытие соединения.
            self.keeps_alive = false;
        }
        self.close_head(&mut out);
        self.stage = Stage::Stream { is_chunked };
        self.write(out.as_slice())
    }

    /// Отправляет часть потока сразу, без накопления.
    pub fn send(&mut self, bytes: &[u8]) -> Result<(), HttpError> {
        let is_chunked = match self.stage {
            Stage::Stream { is_chunked } => is_chunked,
            _ => return Err(HttpError::Usage("поток ответа не начат".to_string())),
        };
        // Пустой кусок означал бы конец потока.
        if bytes.is_empty() || self.is_head {
            return Ok(());
        }
        if !is_chunked {
            return self.write(bytes);
        }
        let mut out = format!("{:x}\r\n", bytes.len()).into_bytes();
        out.extend_from_slice(bytes);
        out.extend_from_slice(b"\r\n");
        self.write(out.as_slice())
    }

    pub fn send_event(&mut self, event: &Event) -> Result<(), HttpError> {
        self.send(event.to_text().as_bytes())
    }

    /// Заканчивает поток. Без вызова это сделает сервер.
    pub fn finish(&mut self) -> Result<(), HttpError> {
        let stage = self.stage;
        self.stage = Stage::Done;
        if stage == (Stage::Stream { is_chunked: true }) && !self.is_head {
            return self.write(b"0\r\n\r\n");
        }
        Ok(())
    }

    /// Закрыл ли клиент соединение. Долгий обработчик и поток событий проверяют это
    /// время от времени: ответ уже никому не нужен.
    pub fn is_peer_gone(&self) -> bool {
        self.wire.probe() == Probe::Gone
    }

    /// Останавливается ли сервер: потоку событий пора закончиться.
    pub fn is_stopping(&self) -> bool {
        self.stopper.is_stopping()
    }

    /// Закрыть соединение после этого ответа. Действует, пока ответ не начат.
    pub fn close_after(&mut self) {
        self.keeps_alive = false;
    }

    // ---- Для сервера

    fn write(&mut self, bytes: &[u8]) -> Result<(), HttpError> {
        self.wire
            .write(bytes, self.config.write_time, Deadline::never())
    }

    /// Статус и заголовки обработчика, без пустой строки.
    fn open_response(&mut self, status: u16, headers: &Headers) -> Result<Vec<u8>, HttpError> {
        if self.stage != Stage::Nothing {
            return Err(HttpError::Usage("ответ уже отправлен".to_string()));
        }
        if status < 200 || status > 999 {
            return Err(HttpError::Usage(format!("недопустимый статус {}", status)));
        }
        let mut out = format!("HTTP/1.1 {} {}\r\n", status, reason(status)).into_bytes();
        push_headers(&mut out, headers)?;
        if headers.get("date").is_none() {
            push_header(&mut out, "date", date_now().as_str());
        }
        Ok(out)
    }

    fn close_head(&mut self, out: &mut Vec<u8>) {
        let is_left = self
            .body
            .declared()
            .is_none_or(|length| length <= DRAIN_LIMIT as u64);
        // Ждущий `100 Continue` клиент может и прислать тело, и не прислать его:
        // где начнётся следующий запрос, уже не узнать.
        if self.is_waiting || !is_left || self.stopper.is_stopping() {
            self.keeps_alive = false;
        }
        if !self.keeps_alive {
            push_header(out, "connection", "close");
        } else if self.minor == 0 {
            push_header(out, "connection", "keep-alive");
        }
        out.extend_from_slice(b"\r\n");
    }

    /// Ждёт следующий запрос. `None` — соединение пора закрыть.
    pub(crate) fn next_request(&mut self, is_first: bool) -> Result<Option<Request>, HttpError> {
        let time = if is_first {
            self.config.head_time
        } else {
            self.config.idle_time
        };
        if !self.wait_input(is_first, Deadline::after(time))? {
            return Ok(None);
        }
        // Пока заголовки не прочитаны, отвечать можно только отказом.
        self.stage = Stage::Nothing;
        self.body = Body::new(None);
        self.is_head = false;
        self.is_waiting = false;
        self.keeps_alive = false;
        let deadline = Deadline::after(self.config.head_time);
        let bytes = match self.read_head(deadline)? {
            Some(bytes) => bytes,
            None => return Ok(None),
        };
        let head = parse_request(bytes.as_slice()).map_err(refused)?;
        self.minor = head.minor;
        self.is_head = head.method.as_str() == "HEAD";
        self.body = Body::new(framing(&head.headers, head.minor).map_err(refused)?);
        self.is_waiting = head.minor > 0
            && !self.body.is_done()
            && head.headers.has_word("expect", "100-continue");
        self.keeps_alive = if head.minor > 0 {
            !head.headers.has_word("connection", "close")
        } else {
            head.headers.has_word("connection", "keep-alive")
        };
        Ok(Some(Request::new(head, self.peer)))
    }

    /// Недочитанные заголовки уступают место новому соединению: иначе все места занял бы один
    /// клиент, который их не дописывает.
    fn read_head(&mut self, deadline: Deadline) -> Result<Option<Vec<u8>>, HttpError> {
        let started = Instant::now();
        loop {
            if !starts_with_method(self.wire.unread()) {
                return Err(refused(bad("invalid request line")));
            }
            let step = Deadline::after(IDLE_STEP).earlier(deadline);
            match self.wire.read_head(self.config.max_head, step) {
                Err(HttpError::Timeout) if deadline.left().is_ok() => {}
                outcome => return outcome,
            }
            if started.elapsed() >= HEAD_GRACE && self.stopper.should_close_idle() {
                return Ok(None);
            }
        }
    }

    /// Ждёт первый байт запроса. `false` — его уже не будет или ждать больше нельзя.
    fn wait_input(&mut self, is_first: bool, deadline: Deadline) -> Result<bool, HttpError> {
        let started = Instant::now();
        loop {
            // Пустые строки перед запросом пропускаются: их шлют старые клиенты.
            while self.wire.unread().starts_with(b"\r\n") {
                self.wire.skip(2);
            }
            let unread = self.wire.unread();
            if unread.len() > 1 || (unread.len() == 1 && unread[0] != b'\r') {
                return Ok(true);
            }
            // Запрос только что принятого соединения, скорее всего, уже в пути.
            let may_yield = !is_first || started.elapsed() >= HEAD_GRACE;
            if self.stopper.is_stopping()
                || (may_yield && self.stopper.should_close_idle())
                || deadline.left().is_err()
            {
                return Ok(false);
            }
            match self.wire.fill(Deadline::after(IDLE_STEP).earlier(deadline)) {
                Ok(0) => return Ok(false),
                Ok(_) | Err(HttpError::Timeout) => {}
                Err(error) => return Err(error),
            }
        }
    }

    /// Завершает обмен после обработчика. `true` — соединение готово к новому запросу.
    pub(crate) fn complete(&mut self, result: Result<(), HttpError>) -> bool {
        let is_failed = result.is_err();
        let is_sent = match (result, self.stage) {
            (Err(HttpError::Closed), _) | (Err(HttpError::Io(_)), _) => return false,
            // Обрыв потока без завершающего куска: клиент увидит, что ответ неполон.
            (Err(_), Stage::Stream { .. }) => return false,
            (Err(error), Stage::Nothing) => self.refuse(&error).is_ok(),
            (Ok(()), Stage::Nothing) => self
                .respond(&Response::text(500, "handler sent no response"))
                .is_ok(),
            (_, _) => self.finish().is_ok(),
        };
        if !is_sent {
            return false;
        }
        if self.keeps_alive && !self.is_waiting {
            let deadline = Deadline::after(DRAIN_TIME);
            if self
                .body
                .read_all(&mut self.wire, DRAIN_LIMIT, deadline)
                .is_ok()
            {
                return true;
            }
        }
        // Клиент ещё может слать то, чего уже никто не прочтёт.
        if is_failed || !self.body.is_done() || self.wire.probe() == Probe::Ready {
            self.wire.close_gently();
        }
        false
    }

    /// Ответ на запрос, который не удалось принять.
    pub(crate) fn refuse(&mut self, error: &HttpError) -> Result<(), HttpError> {
        self.close_after();
        let status = error.status();
        let text = match error {
            HttpError::Protocol(refusal) => refusal.text,
            _ => reason(status),
        };
        self.respond(&Response::text(status, text))
    }
}
