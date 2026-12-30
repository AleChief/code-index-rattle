//! Строки таблиц, которые зависят только от самого файла: пока он не изменился, их берут из
//! прежних данных.

use crate::factories::shared;
use crate::meta_forms::MetaMaps;
use crate::module_variables::module_variable_users;
use crate::modules::{classify_module, is_exported};
use crate::sources::marks;
use crate::usages::usages_of_module;
use ci_base::index::Index;
use ci_base::rows::{Calls, Function};
use ci_bsl_base::{
    CodeUsage, DirectEdgeFile, ExportedProc, ModuleVariableUser, Pool, Procedure, SourceFile,
};
use std::collections::HashSet;

/// Строки одного файла.
#[derive(Default)]
pub struct Own {
    pub file: SourceFile,
    pub procedures: Vec<Procedure>,
    pub exports: Vec<ExportedProc>,
    /// Различные вызовы до отсева, по возрастанию.
    pub direct: Vec<DirectEdgeFile>,
    pub users: Vec<ModuleVariableUser>,
    pub usages: Vec<CodeUsage>,
}

/// Разбирает файлы один за другим.
pub struct OwnReader {
    maps: MetaMaps,
    pool: Pool,
}

/// Запись о файле, строк которого ещё нет.
pub fn source_file(index: &Index, at: usize) -> SourceFile {
    let info = &index.files[at];
    SourceFile {
        path: info.path.as_str().into(),
        content_hash: info.content_hash.as_str().into(),
        language: info.language.as_str().into(),
        marks: marks(info),
        ..SourceFile::default()
    }
}

/// Относятся ли прежние строки файла к тому же содержимому.
pub fn is_same_file(a: &SourceFile, b: &SourceFile) -> bool {
    a.content_hash == b.content_hash && a.language == b.language && a.marks == b.marks
}

impl OwnReader {
    pub fn new() -> OwnReader {
        OwnReader {
            maps: MetaMaps::new(),
            pool: Pool::default(),
        }
    }

    /// `at` — номер файла в индексе.
    pub fn read(&mut self, index: &Index, at: usize) -> Own {
        let mut file = source_file(index, at);
        file.language = self.pool.take(file.language.as_str());
        let mut own = Own::default();
        if index.files[at].functions > 0 {
            let rows = index.rows(at);
            own.procedures = self.procedures(&rows.functions);
            own.exports = self.exports(&file, &rows.functions);
        }
        if index.files[at].calls > 0 {
            own.direct = self.direct(&file, &index.calls(at));
            own.users = module_variable_users(index, at, &own.direct);
        }
        own.usages = usages_of_module(index, at, &self.maps, &file.path, &mut self.pool);
        file.shared = shared(index, at).map(|text| self.pool.take(text.as_str()));
        file.procedures = own.procedures.len();
        file.exports = own.exports.len();
        file.direct = own.direct.len();
        file.users = own.users.len();
        file.usages = own.usages.len();
        own.file = file;
        own
    }

    fn procedures(&mut self, functions: &[Function]) -> Vec<Procedure> {
        let mut out = Vec::with_capacity(functions.len());
        for function in functions {
            out.push(Procedure {
                name: self.pool.take(function.name.as_str()),
                is_exported: is_exported(function),
                is_override: function.override_type.is_some(),
            });
        }
        out
    }

    /// Экспортные процедуры в порядке кода.
    fn exports(&mut self, file: &SourceFile, functions: &[Function]) -> Vec<ExportedProc> {
        let mut out = Vec::new();
        let mut seen: HashSet<&str> = HashSet::new();
        let module = classify_module(file.path.as_str());
        let kind = self.pool.take(module.kind);
        let owner = self.pool.maybe(module.owner.as_deref());
        let folder = self.pool.maybe(module.folder.as_deref());
        for function in functions {
            if function.name.is_empty()
                || !is_exported(function)
                || !seen.insert(function.name.as_str())
            {
                continue;
            }
            out.push(ExportedProc {
                path: file.path.clone(),
                name: self.pool.take(function.name.as_str()),
                kind: kind.clone(),
                owner: owner.clone(),
                folder: folder.clone(),
            });
        }
        out
    }

    /// Берутся файлы всех языков, как в оригинале.
    fn direct(&mut self, file: &SourceFile, calls: &Calls) -> Vec<DirectEdgeFile> {
        let mut out = Vec::new();
        let mut seen: HashSet<(&str, &str)> = HashSet::new();
        let mut at = 0;
        while let Some(call) = calls.get(at) {
            if seen.insert((call.caller, call.callee)) {
                out.push(DirectEdgeFile {
                    caller: self.pool.take(call.caller),
                    callee: self.pool.take(call.callee),
                    source_file: file.path.clone(),
                });
            }
            at += 1;
        }
        out.sort_by(|a: &DirectEdgeFile, b: &DirectEdgeFile| {
            a.caller
                .cmp(&b.caller)
                .then_with(|| a.callee.cmp(&b.callee))
        });
        out
    }
}
