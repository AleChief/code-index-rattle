//! Срок вызова. Прервать поток извне нельзя, поэтому каждый цикл, длину которого задаёт
//! ввод, сам сверяется с часами и заканчивается.
//!
//! После срока функции отдают что успели или любую ошибку: ответ уже никому не нужен,
//! и `call_until` заменяет его отказом.

use std::time::Instant;

/// До какого момента можно работать. По умолчанию срока нет.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Clock {
    until: Option<Instant>,
}

impl Clock {
    pub fn new(until: Option<Instant>) -> Clock {
        Clock { until }
    }

    pub fn is_over(&self) -> bool {
        match self.until {
            Some(until) => Instant::now() >= until,
            None => false,
        }
    }
}

/// Сколько работы проходит между взглядами на часы.
const STEP: usize = 1 << 16;

/// Счёт работы внутри одного цикла: на часы он смотрит изредка.
pub struct Meter {
    clock: Clock,
    left: usize,
    is_over: bool,
}

impl Meter {
    pub fn new(clock: Clock) -> Meter {
        Meter {
            clock,
            left: STEP,
            is_over: false,
        }
    }

    pub fn is_over(&self) -> bool {
        self.is_over
    }

    /// Учесть работу. Истина — срок вышел, пора заканчивать.
    pub fn spend(&mut self, work: usize) -> bool {
        if self.is_over {
            return true;
        }
        if self.left > work {
            self.left -= work;
            return false;
        }
        self.left = STEP;
        self.is_over = self.clock.is_over();
        self.is_over
    }
}
