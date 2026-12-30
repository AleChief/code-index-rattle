//! Новое состояние данных из прежнего: что осталось и что пришло взамен.

use crate::part::{Run, add_run};
use crate::rows::{Row, Rows, TABLES};
use crate::tables::Tables;
use crate::writer::{About, build, put_part};
use crate::{Hash, Side};
use ci_bsl_base::ProcedureTerms;
use std::io;
use std::mem::take;

/// Во сколько раз меньше основы должны быть изменения: с ними каждое чтение дороже, а
/// запись основы — это десятки мегабайт.
const SHARE: usize = 8;

/// Таблицы собираются от начала к концу: прежние строки берутся по номерам, новые
/// подаются сами.
pub struct Patch<'a> {
    old: &'a Tables,
    /// По таблицам: участки прежних строк и новых (`is_new`).
    runs: Vec<Vec<Run>>,
    rows: Rows,
}

/// То же, но разложенное на строки основы и строки изменений.
pub(crate) struct Settled {
    runs: Vec<Vec<Run>>,
    rows: Rows,
}

impl<'a> Patch<'a> {
    pub fn new(old: &'a Tables) -> Patch<'a> {
        Patch {
            old,
            runs: vec![Vec::new(); TABLES],
            rows: Rows::default(),
        }
    }

    /// Прежние строки `start..start + len`.
    pub fn keep<T: Row>(&mut self, start: usize, len: usize) {
        add_run(
            &mut self.runs[T::table()],
            Run {
                is_new: false,
                start,
                len,
            },
        );
    }

    /// Строки `rows` вместо прежних `start..start + len`. Общее начало и общий конец
    /// остаются прежними.
    pub fn put<T: Row + PartialEq>(
        &mut self,
        start: usize,
        len: usize,
        rows: Vec<T>,
    ) -> io::Result<()> {
        let old = self.old.slice::<T>(start, len)?;
        let least = old.len().min(rows.len());
        let mut before = 0;
        while before < least && old[before] == rows[before] {
            before += 1;
        }
        let mut after = 0;
        while after < least - before && old[old.len() - 1 - after] == rows[rows.len() - 1 - after] {
            after += 1;
        }
        self.keep::<T>(start, before);
        let count = rows.len() - before - after;
        let list = T::list(&mut self.rows);
        let new = Run {
            is_new: true,
            start: list.len(),
            len: count,
        };
        let mut at = 0;
        for row in rows {
            if at >= before && at < before + count {
                list.push(row);
            }
            at += 1;
        }
        add_run(&mut self.runs[T::table()], new);
        self.keep::<T>(start + old.len() - after, after);
        Ok(())
    }

    /// Одна таблица: прежние строки, которых нет в основе, переходят в новые изменения.
    pub(crate) fn settle<T: Row>(&mut self, out: &mut Settled) -> io::Result<()> {
        let table = T::table();
        let mut fresh = take(T::list(&mut self.rows)).into_iter();
        let mut runs = Vec::new();
        for run in &self.runs[table] {
            let pieces = if run.is_new {
                vec![*run]
            } else {
                self.old.pieces(table, run.start, run.len)
            };
            let mut number = run.start;
            for piece in pieces {
                if !piece.is_new {
                    add_run(&mut runs, piece);
                    number += piece.len;
                    continue;
                }
                let list = T::list(&mut out.rows);
                let start = list.len();
                if run.is_new {
                    while list.len() < start + piece.len {
                        match fresh.next() {
                            Some(row) => list.push(row),
                            None => break,
                        }
                    }
                } else {
                    list.append(&mut self.old.slice::<T>(number, piece.len)?);
                    number += piece.len;
                }
                let len = list.len() - start;
                add_run(
                    &mut runs,
                    Run {
                        is_new: true,
                        start,
                        len,
                    },
                );
            }
        }
        out.runs[table] = runs;
        Ok(())
    }

    /// Изменения к прежней основе, а если их набралось много — новая основа: такая же, как
    /// при построении с нуля.
    pub fn finish(mut self, digest: &Hash, sides: &[Side]) -> io::Result<Tables> {
        let mut settled = Settled {
            runs: vec![Vec::new(); TABLES],
            rows: Rows::default(),
        };
        self.settle_all(&mut settled)?;
        let base = self.old.base();
        let about = About {
            digest,
            sides,
            base: base.pages.print(),
            kept: kept_trigrams(self.old, &settled.runs[ProcedureTerms::table()])?,
            runs: settled.runs,
        };
        let part = put_part(&settled.rows.data, &settled.rows.terms, &about)?;
        drop(settled.rows);
        let (mut changed, mut total) = (0usize, 0usize);
        for table in 0..TABLES {
            changed += part.counts[table];
            total += base.counts[table];
        }
        let tables = Tables::with_changes(base.clone(), part)?;
        if changed <= total / SHARE {
            return Ok(tables);
        }
        tables.whole()
    }
}

impl Tables {
    /// Те же данные одной основой.
    pub fn whole(&self) -> io::Result<Tables> {
        let data = self.to_data();
        let terms = self.slice::<ProcedureTerms>(0, self.terms_count())?;
        if let Some(problem) = self.problem() {
            return Err(io::Error::other(problem));
        }
        build(&data, &terms, &self.digest(), &self.sides()?)
    }
}

/// Троек символов в словах основы, которые остаются: всё, кроме строк между участками.
fn kept_trigrams(old: &Tables, runs: &[Run]) -> io::Result<u64> {
    let base = old.base();
    let mut dropped = Vec::new();
    let mut at = 0;
    for run in runs {
        if !run.is_new {
            dropped.push((at, run.start));
            at = run.start + run.len;
        }
    }
    dropped.push((at, base.counts[ProcedureTerms::table()]));
    let mut total = base.head.total;
    for (start, end) in dropped {
        for row in base.rows::<ProcedureTerms>(start, end.saturating_sub(start))? {
            let length = row.terms.chars().count().saturating_sub(2);
            total = total.saturating_sub(length as u64);
        }
    }
    Ok(total)
}
