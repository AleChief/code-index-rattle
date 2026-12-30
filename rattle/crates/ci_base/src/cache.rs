//! Недавно прочитанное с диска: текст, записи и вызовы нескольких файлов.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

struct Slot<T> {
    file: usize,
    value: Arc<T>,
    weight: usize,
    /// Номер последнего обращения.
    used: u64,
}

struct Slots<T> {
    slots: Vec<Slot<T>>,
    weight: usize,
    clock: u64,
}

/// Полка не больше чем на `most` файлов общим весом до `heaviest`. Один файл
/// помещается всегда.
pub(crate) struct Shelf<T> {
    most: usize,
    heaviest: usize,
    slots: Mutex<Slots<T>>,
}

impl<T> Shelf<T> {
    pub fn new(most: usize, heaviest: usize) -> Shelf<T> {
        Shelf {
            most,
            heaviest,
            slots: Mutex::new(Slots {
                slots: Vec::new(),
                weight: 0,
                clock: 0,
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Slots<T>> {
        self.slots.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn get(&self, file: usize) -> Option<Arc<T>> {
        let mut shelf = self.lock();
        shelf.clock += 1;
        let clock = shelf.clock;
        for slot in &mut shelf.slots {
            if slot.file == file {
                slot.used = clock;
                return Some(slot.value.clone());
            }
        }
        None
    }

    pub fn put(&self, file: usize, value: Arc<T>, weight: usize) {
        let mut shelf = self.lock();
        shelf.clock += 1;
        let used = shelf.clock;
        while !shelf.slots.is_empty()
            && (shelf.slots.len() >= self.most || shelf.weight + weight > self.heaviest)
        {
            let mut oldest = 0;
            let mut at = 1;
            while at < shelf.slots.len() {
                if shelf.slots[at].used < shelf.slots[oldest].used {
                    oldest = at;
                }
                at += 1;
            }
            let gone = shelf.slots.swap_remove(oldest);
            shelf.weight -= gone.weight;
        }
        shelf.weight += weight;
        shelf.slots.push(Slot {
            file,
            value,
            weight,
            used,
        });
    }
}
