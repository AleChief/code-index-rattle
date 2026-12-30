//! Соединение с буфером чтения и сроками.

use crate::error::{HttpError, Refusal, bad, refused, socket_error};
use crate::head::{chunk_size, find_end, has_bare_newline, read_headers};
use crate::headers::Framing;
use std::io;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};
use std::time::{Duration, Instant};

/// Столько читается за раз.
const PIECE: usize = 16 * 1024;
/// Столько пишется за раз: срок записи отсчитывается для каждой порции.
const WRITE_PIECE: usize = 64 * 1024;
/// Сколько при закрытии вычитывать то, что другая сторона ещё шлёт, и сколько
/// ждать следующей порции.
const CLOSE_TIME: Duration = Duration::from_secs(2);
const CLOSE_STEP: Duration = Duration::from_millis(500);
/// Самая длинная строка с размером куска.
const MAX_CHUNK_LINE: usize = 1024;
/// Заголовки после последнего куска.
const MAX_TRAILERS: usize = 16 * 1024;
/// Расширения кусков за всё тело: иначе служебных байтов может быть без конца.
const MAX_EXTENSIONS: usize = 16 * 1024;

/// Момент, к которому надо успеть.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Deadline {
    at: Option<Instant>,
}

impl Deadline {
    pub fn after(time: Duration) -> Deadline {
        Deadline {
            at: Instant::now().checked_add(time),
        }
    }

    pub fn never() -> Deadline {
        Deadline { at: None }
    }

    /// Сколько осталось; нуля не бывает: такой тайм-аут сокет не принимает.
    pub fn left(&self) -> Result<Option<Duration>, HttpError> {
        let at = match self.at {
            Some(at) => at,
            None => return Ok(None),
        };
        match at.checked_duration_since(Instant::now()) {
            Some(left) if left >= Duration::from_micros(1) => Ok(Some(left)),
            _ => Err(HttpError::Timeout),
        }
    }

    /// Более ранний из двух.
    pub fn earlier(self, other: Deadline) -> Deadline {
        match (self.at, other.at) {
            (Some(mine), Some(its)) if its < mine => other,
            (None, _) => other,
            _ => self,
        }
    }
}

/// Что пришло на соединение, пока его никто не читал.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Probe {
    /// Ничего, соединение живо.
    Quiet,
    /// Есть непрочитанные данные.
    Ready,
    /// Другая сторона закрыла соединение.
    Gone,
}

pub(crate) struct Wire {
    stream: TcpStream,
    buffer: Vec<u8>,
    /// Начало непрочитанного в `buffer`.
    at: usize,
}

impl Wire {
    pub fn new(stream: TcpStream) -> Wire {
        // Без этого маленькие ответы ждали бы подтверждения предыдущих.
        let _ = stream.set_nodelay(true);
        Wire {
            stream,
            buffer: Vec::new(),
            at: 0,
        }
    }

    pub fn unread(&self) -> &[u8] {
        &self.buffer[self.at..]
    }

    pub fn skip(&mut self, count: usize) {
        self.at = self.at.saturating_add(count).min(self.buffer.len());
        if self.at == self.buffer.len() {
            self.buffer.clear();
            self.at = 0;
        }
    }

    /// Дочитывает в буфер, что пришло. 0 — другая сторона больше ничего не пришлёт.
    pub fn fill(&mut self, deadline: Deadline) -> Result<usize, HttpError> {
        if self.at > 0 {
            self.buffer.drain(..self.at);
            self.at = 0;
        }
        let mut piece = [0u8; PIECE];
        let count = self.read(&mut piece, deadline)?;
        self.buffer.extend_from_slice(&piece[..count]);
        Ok(count)
    }

    fn read(&mut self, piece: &mut [u8], deadline: Deadline) -> Result<usize, HttpError> {
        loop {
            if let Err(error) = self.stream.set_read_timeout(deadline.left()?) {
                return Err(socket_error(&error));
            }
            match self.stream.read(piece) {
                Ok(count) => return Ok(count),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(socket_error(&error)),
            }
        }
    }

    /// На каждую порцию отводится `time`, а на всё вместе — `limit`.
    pub fn write(
        &mut self,
        bytes: &[u8],
        time: Duration,
        limit: Deadline,
    ) -> Result<(), HttpError> {
        let mut start = 0;
        while start < bytes.len() {
            let end = bytes.len().min(start + WRITE_PIECE);
            self.write_piece(&bytes[start..end], Deadline::after(time).earlier(limit))?;
            start = end;
        }
        Ok(())
    }

    fn write_piece(&mut self, bytes: &[u8], deadline: Deadline) -> Result<(), HttpError> {
        let mut start = 0;
        while start < bytes.len() {
            if let Err(error) = self.stream.set_write_timeout(deadline.left()?) {
                return Err(socket_error(&error));
            }
            match self.stream.write(&bytes[start..]) {
                Ok(0) => return Err(HttpError::Closed),
                Ok(count) => start += count,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(socket_error(&error)),
            }
        }
        Ok(())
    }

    /// Смотрит, что пришло; не ждёт и ничего не вычитывает.
    pub fn probe(&self) -> Probe {
        if !self.unread().is_empty() {
            return Probe::Ready;
        }
        if self.stream.set_nonblocking(true).is_err() {
            return Probe::Gone;
        }
        let mut byte = [0u8; 1];
        let probe = match self.stream.peek(&mut byte) {
            Ok(0) => Probe::Gone,
            Ok(_) => Probe::Ready,
            Err(error) => match error.kind() {
                io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted => Probe::Quiet,
                _ => Probe::Gone,
            },
        };
        if self.stream.set_nonblocking(false).is_err() {
            return Probe::Gone;
        }
        probe
    }

    /// Закрывает соединение так, чтобы ответ дошёл: если закрыть сокет с непрочитанными
    /// данными, система пошлёт сброс, и другая сторона может потерять ответ.
    pub fn close_gently(&mut self) {
        if self.stream.shutdown(Shutdown::Write).is_err() {
            return;
        }
        let deadline = Deadline::after(CLOSE_TIME);
        let mut piece = [0u8; PIECE];
        while let Ok(count) = self.read(&mut piece, Deadline::after(CLOSE_STEP).earlier(deadline)) {
            if count == 0 {
                return;
            }
        }
    }

    /// Стартовая строка и заголовки вместе с пустой строкой после них.
    ///
    /// `None` — соединение закрыто до первого байта.
    pub fn read_head(
        &mut self,
        limit: usize,
        deadline: Deadline,
    ) -> Result<Option<Vec<u8>>, HttpError> {
        let mut seen = 0;
        loop {
            // Искать надо с запасом: конец мог прийти двумя порциями.
            if let Some(end) = find_end(self.unread(), seen) {
                if end <= limit {
                    let head = self.unread()[..end].to_vec();
                    self.skip(end);
                    return Ok(Some(head));
                }
            }
            if has_bare_newline(self.unread(), seen) {
                return Err(refused(bad("line does not end with CRLF")));
            }
            seen = self.unread().len().saturating_sub(3);
            if self.unread().len() >= limit {
                return Err(refused(Refusal {
                    status: 431,
                    text: "headers are too long",
                }));
            }
            if self.fill(deadline)? == 0 {
                if self.unread().is_empty() {
                    return Ok(None);
                }
                return Err(HttpError::Closed);
            }
        }
    }

    /// Строка до `\r\n` без них, не длиннее `limit`.
    fn read_line(&mut self, limit: usize, deadline: Deadline) -> Result<Vec<u8>, HttpError> {
        let mut seen = 0;
        loop {
            let bytes = self.unread();
            while seen < bytes.len() && bytes[seen] != b'\n' {
                seen += 1;
            }
            if seen > limit {
                return Err(refused(bad("chunk line is too long")));
            }
            if seen < bytes.len() {
                if seen == 0 || bytes[seen - 1] != b'\r' {
                    return Err(refused(bad("line does not end with CRLF")));
                }
                let line = bytes[..seen - 1].to_vec();
                self.skip(seen + 1);
                return Ok(line);
            }
            if self.fill(deadline)? == 0 {
                return Err(HttpError::Closed);
            }
        }
    }
}

/// Непрочитанный остаток тела.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Rest {
    Done,
    Sized(u64),
    /// Перед строкой с размером куска.
    ChunkLine,
    /// Внутри куска: столько байтов до его конца.
    ChunkData(u64),
    UntilClose,
}

/// Чтение тела по частям.
pub(crate) struct Body {
    rest: Rest,
    extensions: usize,
}

impl Body {
    pub fn new(framing: Option<Framing>) -> Body {
        let rest = match framing {
            None | Some(Framing::Sized(0)) => Rest::Done,
            Some(Framing::Sized(length)) => Rest::Sized(length),
            Some(Framing::Chunked) => Rest::ChunkLine,
            Some(Framing::UntilClose) => Rest::UntilClose,
        };
        Body {
            rest,
            extensions: 0,
        }
    }

    pub fn is_done(&self) -> bool {
        self.rest == Rest::Done
    }

    /// Сколько байтов осталось, если это объявлено заранее.
    pub fn declared(&self) -> Option<u64> {
        match self.rest {
            Rest::Done => Some(0),
            Rest::Sized(length) => Some(length),
            _ => None,
        }
    }

    /// Следующая порция тела, не длиннее `most`; пустая — тело кончилось.
    pub fn read_piece(
        &mut self,
        wire: &mut Wire,
        most: usize,
        deadline: Deadline,
    ) -> Result<Vec<u8>, HttpError> {
        loop {
            let left = match self.rest {
                Rest::Done => return Ok(Vec::new()),
                Rest::Sized(left) | Rest::ChunkData(left) => left,
                Rest::UntilClose => u64::MAX,
                Rest::ChunkLine => {
                    self.read_chunk_line(wire, deadline)?;
                    continue;
                }
            };
            if wire.unread().is_empty() && wire.fill(deadline)? == 0 {
                if self.rest == Rest::UntilClose {
                    self.rest = Rest::Done;
                    continue;
                }
                return Err(HttpError::Closed);
            }
            let mut count = wire.unread().len().min(most);
            if (count as u64) > left {
                count = left as usize;
            }
            let piece = wire.unread()[..count].to_vec();
            wire.skip(count);
            self.advance(wire, count as u64, deadline)?;
            return Ok(piece);
        }
    }

    fn advance(
        &mut self,
        wire: &mut Wire,
        count: u64,
        deadline: Deadline,
    ) -> Result<(), HttpError> {
        match self.rest {
            Rest::Sized(left) if left <= count => self.rest = Rest::Done,
            Rest::Sized(left) => self.rest = Rest::Sized(left - count),
            Rest::ChunkData(left) if left > count => self.rest = Rest::ChunkData(left - count),
            Rest::ChunkData(_) => {
                self.rest = Rest::ChunkLine;
                while wire.unread().len() < 2 {
                    if wire.fill(deadline)? == 0 {
                        return Err(HttpError::Closed);
                    }
                }
                if !wire.unread().starts_with(b"\r\n") {
                    return Err(refused(bad("chunk does not end with CRLF")));
                }
                wire.skip(2);
            }
            _ => {}
        }
        Ok(())
    }

    fn read_chunk_line(&mut self, wire: &mut Wire, deadline: Deadline) -> Result<(), HttpError> {
        let line = wire.read_line(MAX_CHUNK_LINE, deadline)?;
        let size = match chunk_size(line.as_slice()) {
            Some(size) => size,
            None => return Err(refused(bad("invalid chunk size"))),
        };
        // Обычная строка — до 16 цифр; остальное — расширения.
        self.extensions += line.len().saturating_sub(16);
        if self.extensions > MAX_EXTENSIONS {
            return Err(refused(bad("chunk extensions are too long")));
        }
        if size > 0 {
            self.rest = Rest::ChunkData(size);
            return Ok(());
        }
        self.read_trailers(wire, deadline)?;
        self.rest = Rest::Done;
        Ok(())
    }

    /// Заголовки после последнего куска проверяются и отбрасываются.
    fn read_trailers(&mut self, wire: &mut Wire, deadline: Deadline) -> Result<(), HttpError> {
        let mut trailers: Vec<u8> = Vec::new();
        loop {
            let line = wire.read_line(MAX_TRAILERS, deadline)?;
            trailers.extend_from_slice(line.as_slice());
            trailers.extend_from_slice(b"\r\n");
            if trailers.len() > MAX_TRAILERS {
                return Err(refused(bad("trailers are too long")));
            }
            if line.is_empty() {
                break;
            }
        }
        let mut at = 0;
        match read_headers(trailers.as_slice(), &mut at) {
            Ok(_) => Ok(()),
            Err(refusal) => Err(refused(refusal)),
        }
    }

    /// Всё тело. Если оно длиннее `limit`, отказ наступает как можно раньше.
    pub fn read_all(
        &mut self,
        wire: &mut Wire,
        limit: usize,
        deadline: Deadline,
    ) -> Result<Vec<u8>, HttpError> {
        if let Some(declared) = self.declared() {
            if declared > limit as u64 {
                return Err(HttpError::TooLarge(limit));
            }
        }
        let mut body: Vec<u8> = Vec::new();
        while !self.is_done() {
            let piece = self.read_piece(wire, PIECE, deadline)?;
            if piece.len() > limit - body.len() {
                return Err(HttpError::TooLarge(limit));
            }
            body.extend_from_slice(piece.as_slice());
        }
        Ok(body)
    }
}
