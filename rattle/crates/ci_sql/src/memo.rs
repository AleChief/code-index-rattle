//! Ответы подзапроса, зависящего от внешней строки: при тех же значениях внешних
//! столбцов он второй раз не выполняется.

use crate::error::Res;
use crate::exec::{Rt, Vals, weight};
use crate::set::RowTable;
use crate::value::{Collation, Value};

/// После скольких новых значений решать, есть ли от запоминания толк.
const TRIAL: usize = 1000;
/// Больше ответов одного подзапроса не хранится.
const MAX_ANSWERS: usize = 200_000;

#[derive(Clone, Default)]
pub struct Memo<'a> {
    keys: RowTable<'a>,
    answers: Vec<Option<Vals<'a>>>,
    hits: usize,
    /// Повторов мало: ответы больше не запоминаются.
    off: bool,
    used: usize,
}

/// Что известно об ответе подзапроса.
pub enum Recall<'a> {
    Known(Option<Vals<'a>>),
    /// Ответа ещё нет; значения внешних столбцов, при которых его нужно запомнить.
    New(Vec<Value<'a>>),
    /// Запоминать не нужно.
    Off,
}

/// Различие, которого не видит сравнение: 1 и 1.0, 0.0 и -0.0, текст и JSON.
fn kind(value: &Value) -> i64 {
    match value {
        Value::Null => 0,
        Value::Int(_) => 1,
        Value::Real(r) => {
            if r.is_sign_negative() {
                2
            } else {
                3
            }
        }
        Value::Json(_) => 4,
        _ => 5,
    }
}

impl<'a, 'p> Rt<'a, 'p> {
    /// Значения внешних столбцов; `None` — запоминать не нужно.
    fn memo_key(&self, select: usize) -> Option<Vec<Value<'a>>> {
        let reads = self.program.selects[select].reads.as_ref()?;
        if self.memos[select].off {
            return None;
        }
        let mut key = Vec::with_capacity(reads.len() * 2);
        for (slot, col) in reads {
            let value = self.read(*slot, *col);
            key.push(Value::Int(kind(&value)));
            key.push(value);
        }
        Some(key)
    }

    /// Есть ли уже ответ подзапроса при нынешних значениях внешних столбцов.
    pub fn recall(&mut self, select: usize) -> Recall<'a> {
        let key = match self.memo_key(select) {
            Some(key) => key,
            None => return Recall::Off,
        };
        let memo = &mut self.memos[select];
        if memo.answers.is_empty() {
            memo.keys = RowTable::new(vec![Collation::Binary; key.len()]);
        }
        match memo.keys.find(&key) {
            Some(at) => {
                memo.hits += 1;
                Recall::Known(memo.answers[at].clone())
            }
            None => Recall::New(key),
        }
    }

    /// Запомнить ответ при значениях, которые вернул `recall`.
    pub fn remember(
        &mut self,
        select: usize,
        key: Vec<Value<'a>>,
        answer: Option<Vals<'a>>,
    ) -> Res<()> {
        let size = weight(&key) + 32 + answer.as_ref().map_or(0, |row| weight(row));
        let memo = &mut self.memos[select];
        let count = memo.answers.len();
        if count == TRIAL && memo.hits < TRIAL / 4 {
            self.memory = self.memory.saturating_sub(memo.used);
            *memo = Memo {
                off: true,
                ..Memo::default()
            };
        } else if count < MAX_ANSWERS {
            memo.keys.insert(&key);
            memo.answers.push(answer);
            memo.used += size;
            self.use_memory(size)?;
        }
        Ok(())
    }
}
