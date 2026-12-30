//! Приём сигналов завершения: программа успевает убрать за собой.

use std::signal::{Signal, Signals};
use std::sync::atomic::{AtomicU32, Ordering};

/// Номер принятого сигнала; 0 — ещё не приходил.
static CAUGHT: AtomicU32 = AtomicU32::new(0);

/// Принимать SIGINT и SIGTERM. Вызывать до запуска первого потока: std иначе откажет, и
/// сигнал завершит программу сразу, как обычно.
pub fn catch() {
    if let Ok(signals) = Signals::new(&[Signal::Interrupt, Signal::Terminate]) {
        std::thread::spawn(move || listen(&signals));
    }
}

fn listen(signals: &Signals) {
    while let Ok(signal) = signals.wait() {
        let number = signal.number();
        // Второй сигнал подряд — просьба не ждать уборки.
        if CAUGHT.swap(number, Ordering::SeqCst) != 0 {
            std::process::exit(128 + number as i32);
        }
    }
}

/// Какой сигнал пришёл.
pub fn caught() -> Option<u32> {
    match CAUGHT.load(Ordering::SeqCst) {
        0 => None,
        number => Some(number),
    }
}
