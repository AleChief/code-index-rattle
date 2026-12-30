//! Процедуры и экспорты всех файлов: по ним ищутся адреса вызовов.

use ci_bsl_base::{ExportedProc, Procedure, SourceFile};

/// Файлы по возрастанию пути; номер файла здесь — его место в `files`, а не в индексе.
#[derive(Default)]
pub struct Facts {
    pub files: Vec<SourceFile>,
    pub procedures: Vec<Procedure>,
    pub exports: Vec<ExportedProc>,
    /// Где начинаются строки каждого файла.
    procedures_at: Vec<usize>,
    exports_at: Vec<usize>,
}

fn part<T>(rows: &[T], start: usize, count: usize) -> &[T] {
    rows.get(start..start.saturating_add(count)).unwrap_or(&[])
}

impl Facts {
    pub fn new(
        files: Vec<SourceFile>,
        procedures: Vec<Procedure>,
        exports: Vec<ExportedProc>,
    ) -> Facts {
        let mut procedures_at = Vec::with_capacity(files.len());
        let mut exports_at = Vec::with_capacity(files.len());
        let (mut procedure, mut export) = (0usize, 0usize);
        for file in &files {
            procedures_at.push(procedure);
            exports_at.push(export);
            procedure = procedure.saturating_add(file.procedures);
            export = export.saturating_add(file.exports);
        }
        Facts {
            files,
            procedures,
            exports,
            procedures_at,
            exports_at,
        }
    }

    pub fn find(&self, path: &str) -> Option<usize> {
        let found = self
            .files
            .binary_search_by(|file: &SourceFile| file.path.as_str().cmp(path));
        found.ok()
    }

    /// Процедуры файла в порядке кода.
    pub fn procedures_of(&self, file: usize) -> &[Procedure] {
        let count = self.files[file].procedures;
        part(&self.procedures, self.procedures_at[file], count)
    }

    pub fn exports_of(&self, file: usize) -> &[ExportedProc] {
        let count = self.files[file].exports;
        part(&self.exports, self.exports_at[file], count)
    }

    /// Процедуры модуля `path`; у неизвестного модуля их нет.
    pub fn procedures_in(&self, path: &str) -> &[Procedure] {
        match self.find(path) {
            Some(file) => self.procedures_of(file),
            None => &[],
        }
    }
}
