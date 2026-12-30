//! Связь потока папки с остальными: остановка, просьба свериться с диском и её исход.

use crate::marks::Marks;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Свежее этого сверка не повторяется, как бы часто о ней ни просили.
const FRESH: Duration = Duration::from_millis(50);
/// Во сколько раз дольше сверки она считается свежей: на большой папке обход не должен
/// занимать всё время.
const FRESH_SHARE: u32 = 5;
/// Столько после правки сверка свежа только на время самой себя: ждут, скорее всего, следующую правку.
const BUSY: Duration = Duration::from_secs(3);
/// Дольше этого сверку не ждут: клиент демона уходит через три секунды.
const LONGEST: Duration = Duration::from_millis(2500);

struct Flags {
    is_stopping: bool,
    /// Кто-то ждёт сверки.
    is_asked: bool,
    /// Поток занят слежением, а не построением: на просьбу он ответит быстро.
    is_watching: bool,
    /// Сколько сверок начато и сколько закончено.
    started: u64,
    done: u64,
    finished: Option<Instant>,
    /// Когда началась последняя сверка и последняя из тех, находки которых уже в индексе.
    began: Option<Instant>,
    applied: Option<Instant>,
    cost: Duration,
    /// Когда спрашивали последний раз.
    asked: Option<Instant>,
    /// Когда последний раз нашлись изменения.
    edited: Option<Instant>,
    marks: Marks,
    /// Отметки сверки, находки которой ещё не в индексе.
    next_marks: Option<Marks>,
}

pub struct Signal {
    flags: Mutex<Flags>,
    changed: Condvar,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wake {
    Stop,
    /// Сверку попросили.
    Asked,
    Timeout,
}

impl Signal {
    pub fn new() -> Signal {
        Signal {
            flags: Mutex::new(Flags {
                is_stopping: false,
                is_asked: false,
                is_watching: false,
                started: 0,
                done: 0,
                finished: None,
                began: None,
                applied: None,
                cost: Duration::ZERO,
                asked: None,
                edited: None,
                marks: Marks::default(),
                next_marks: None,
            }),
            changed: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Flags> {
        match self.flags.lock() {
            Ok(flags) => flags,
            Err(error) => error.into_inner(),
        }
    }

    pub fn stop(&self) {
        self.lock().is_stopping = true;
        self.changed.notify_all();
    }

    pub fn is_stopping(&self) -> bool {
        self.lock().is_stopping
    }

    // ---- Для потока папки

    /// Ждёт просьбы или остановки не дольше `time`.
    pub fn wait(&self, time: Duration) -> Wake {
        let flags = self.lock();
        let waited = self
            .changed
            .wait_timeout_while(flags, time, |flags| !flags.is_stopping && !flags.is_asked);
        let flags = match waited {
            Ok((flags, _)) => flags,
            Err(error) => error.into_inner().0,
        };
        if flags.is_stopping {
            Wake::Stop
        } else if flags.is_asked {
            Wake::Asked
        } else {
            Wake::Timeout
        }
    }

    /// Пауза перед повтором неудавшегося построения. Её прерывает и остановка, и просьба: например,
    /// исправили настройки. `true` — пора остановиться.
    pub fn rest(&self, time: Duration) -> bool {
        let wake = self.wait(time);
        self.lock().is_asked = false;
        wake == Wake::Stop
    }

    /// Пауза, которую прерывает только остановка. `true` — пора остановиться.
    pub fn pause(&self, time: Duration) -> bool {
        let flags = self.lock();
        let waited = self
            .changed
            .wait_timeout_while(flags, time, |flags| !flags.is_stopping);
        match waited {
            Ok((flags, _)) => flags.is_stopping,
            Err(error) => error.into_inner().0.is_stopping,
        }
    }

    /// Построение закончено: на просьбы есть кому ответить, хотя сверки ещё не было.
    pub fn begin_watch(&self) {
        self.lock().is_watching = true;
    }

    /// Начинается сверка. Просьбы, пришедшие позже, ждут следующей.
    pub fn begin_check(&self) {
        let mut flags = self.lock();
        flags.is_watching = true;
        flags.is_asked = false;
        flags.started += 1;
        flags.began = Some(Instant::now());
    }

    /// Сверка закончена и заняла `cost`.
    pub fn end_check(&self, cost: Duration) {
        let mut flags = self.lock();
        flags.is_watching = true;
        flags.done = flags.started;
        flags.applied = flags.began;
        if let Some(marks) = flags.next_marks.take() {
            flags.marks = marks;
        }
        flags.finished = Some(Instant::now());
        flags.cost = cost;
        self.changed.notify_all();
    }

    /// Нашлась долгая работа: кто ждал, пусть узнаёт о ней из состояния папки.
    pub fn release_waiters(&self) {
        let mut flags = self.lock();
        flags.is_watching = false;
        flags.edited = Some(Instant::now());
        drop(flags);
        self.changed.notify_all();
    }

    /// Нашлись изменения, и сейчас они будут применены.
    pub fn note_edit(&self) {
        self.lock().edited = Some(Instant::now());
    }

    /// Папка снова готова, но последняя сверка нашла то, что ещё не применено: свежей её
    /// считать нельзя.
    pub fn resume(&self) {
        let mut flags = self.lock();
        flags.is_watching = true;
        flags.finished = None;
        drop(flags);
        self.changed.notify_all();
    }

    /// Файлы, о которых `ask` спрашивает каждый раз. В силу отметки вступают с концом сверки, когда
    /// индекс уже новый: раньше прежний индекс сошёл бы за свежий.
    pub fn set_marks(&self, marks: Marks) {
        self.lock().next_marks = Some(marks);
    }

    pub fn marks(&self) -> Marks {
        let flags = self.lock();
        match &flags.next_marks {
            Some(marks) => marks.clone(),
            None => flags.marks.clone(),
        }
    }

    /// Сколько времени назад папку спрашивали.
    pub fn since_asked(&self) -> Option<Duration> {
        self.lock().asked.map(|time| time.elapsed())
    }

    // ---- Для остальных

    /// Просит свериться с диском. Возвращает номер сверки, которая ответит на просьбу; `None` —
    /// поток занят построением и ответит нескоро.
    pub fn wake(&self) -> Option<u64> {
        let mut flags = self.lock();
        // Сверка, которая уже идёт, могла пройти мимо последней правки.
        let wanted = flags.started + 1;
        flags.is_asked = true;
        let is_watching = flags.is_watching && !flags.is_stopping;
        drop(flags);
        self.changed.notify_all();
        if is_watching { Some(wanted) } else { None }
    }

    /// Ждёт конца сверки `wanted` или начала долгой работы, но не дольше `limit`.
    pub fn wait_check(&self, wanted: u64, limit: Duration) {
        let flags = self.lock();
        let _ = self.changed.wait_timeout_while(flags, limit, |flags| {
            flags.done < wanted && flags.is_watching && !flags.is_stopping
        });
    }

    /// Просит свериться с диском и ждёт исхода не дольше `limit`. Спросившему годится любая
    /// сверка, которая началась после `since` и уже применена: иначе, пока файлы меняются без
    /// перерыва, каждая новая правка отодвигала бы ответ. Недавняя сверка годится, если с тех пор
    /// не тронуты файлы, которые меняли последними.
    pub fn ask(&self, limit: Duration, since: Instant) {
        let mut flags = self.lock();
        flags.asked = Some(Instant::now());
        if !flags.is_watching || flags.is_stopping || is_enough(&flags, since) {
            return;
        }
        let is_fresh = is_fresh(&flags);
        // Долгую сверку ждут дольше: иначе ответ каждый раз был бы по прежней.
        let limit = limit
            .max(flags.cost.saturating_mul(2))
            .min(LONGEST.max(limit));
        let marks = flags.marks.clone();
        drop(flags);
        if is_fresh && marks.hold() {
            return;
        }
        let mut flags = self.lock();
        flags.is_asked = true;
        self.changed.notify_all();
        let _ = self.changed.wait_timeout_while(flags, limit, |flags| {
            !is_enough(flags, since) && flags.is_watching && !flags.is_stopping
        });
    }
}

fn is_enough(flags: &Flags, since: Instant) -> bool {
    match flags.applied {
        Some(began) => began >= since,
        None => false,
    }
}

fn is_fresh(flags: &Flags) -> bool {
    let Some(finished) = flags.finished else {
        return false;
    };
    let is_busy = match flags.edited {
        Some(edited) => edited.elapsed() < BUSY,
        None => false,
    };
    let share = if is_busy { 1 } else { FRESH_SHARE };
    finished.elapsed() < flags.cost.saturating_mul(share).max(FRESH)
}
