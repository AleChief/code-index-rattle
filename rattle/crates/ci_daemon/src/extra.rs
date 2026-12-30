//! Единственное место, где к репозиторию добавляются инструменты и данные языка.
//!
//! Демон и сервер знают только `Extra`; какому языку что нужно, решается здесь. Сейчас
//! расширение есть у одного языка — 1С (`ci_bsl`).

use crate::changes::{self, Placed, Stamp};
use crate::log;
use ci_base::index::Index;
use ci_base::paths::{BSL_CHANGES_FILE, BSL_FILE, data_file};
use ci_bsl::Bsl;
pub use ci_bsl::Outside;
use ci_bsl_base::MetadataModule;
pub use ci_bsl_graph::terms::ProcedureTerms;
use ci_json::Json;
use ci_tools::bindings::{Bindings, NoBindings};
use ci_tools::{Limits, Reply, ToolSpec};
use std::io;

/// Данные языка к одному индексу. Неизменяемы: к новому индексу нужны новые (Р23).
pub struct Extra {
    /// `None` — языку добавить нечего.
    bsl: Option<Bsl>,
}

/// Что язык знает о вызовах. Живёт, пока идёт вызов инструмента.
pub enum Bound<'a> {
    Nothing(NoBindings),
    Bsl(Box<ci_bsl_tools::BslRepo<'a>>),
}

impl<'a> Bound<'a> {
    pub fn get(&self) -> &dyn Bindings {
        match self {
            Bound::Nothing(nothing) => nothing,
            Bound::Bsl(repo) => &**repo,
        }
    }
}

/// Инструменты языков из `languages`, которых нет среди общих.
pub fn specs(languages: &[String]) -> Vec<ToolSpec> {
    for language in languages {
        if language.as_str() == "bsl" {
            return ci_bsl::specs();
        }
    }
    Vec::new()
}

/// Приводит аргументы инструмента языка к его именам ключей. `schema` — схема инструмента.
pub fn adopt_object_name(tool: &str, schema: &Json, args: &mut Json) {
    ci_bsl_tools::adopt_object_name(tool, schema, args);
}

fn not_built(error: &io::Error) -> String {
    format!("данные языка не построены: {error}")
}

/// Состояние файлов с данными языка: другое — данные пересчитаны.
pub type Stamps = [Option<Stamp>; 2];

pub fn stamps(root: &str) -> Stamps {
    // Изменения пишутся последними, поэтому читаются первыми.
    let changes = changes::stamp(data_file(root, BSL_CHANGES_FILE).as_str());
    [changes, changes::stamp(data_file(root, BSL_FILE).as_str())]
}

/// Файлы с данными языка, какие они сейчас.
pub fn placed(root: &str) -> Placed {
    Placed::of(
        data_file(root, BSL_FILE).as_str(),
        data_file(root, BSL_CHANGES_FILE).as_str(),
    )
}

impl Extra {
    /// Ничего не добавляет: язык без расширения или его данные ещё не готовы.
    pub fn empty() -> Extra {
        Extra { bsl: None }
    }

    /// Есть ли у языка папки свои данные.
    pub fn applies(index: &Index, language: Option<&str>) -> bool {
        ci_bsl::applies(index, language)
    }

    /// Читает данные из папки индекса, а если их нет или они от других файлов — строит.
    /// На диск не пишет. `language` — язык репозитория, если он известен.
    pub fn open(index: &Index, root: &str, language: Option<&str>) -> Result<Extra, String> {
        if !ci_bsl::applies(index, language) {
            return Ok(Extra::empty());
        }
        match ci_bsl::open(index, root) {
            Ok(bsl) => Ok(Extra { bsl: Some(bsl) }),
            Err(error) => Err(not_built(&error)),
        }
    }

    /// То же для папки, которую ведёт демон: он уже сверил данные с диском.
    pub fn follow(index: &Index, root: &str, language: Option<&str>) -> Result<Extra, String> {
        if ci_bsl::applies(index, language) {
            if let Some(bsl) = ci_bsl::read(index, root) {
                return Ok(Extra { bsl: Some(bsl) });
            }
        }
        Extra::open(index, root, language)
    }

    /// Попалась ли при чтении испорченная страница: такие данные нужно открыть заново.
    pub fn is_damaged(&self) -> bool {
        match &self.bsl {
            Some(bsl) => bsl.problem().is_some(),
            None => false,
        }
    }

    /// `false` — во время построения папка менялась, и данные ещё предстоит уточнить.
    pub fn is_settled(&self) -> bool {
        match &self.bsl {
            Some(bsl) => bsl.is_settled(),
            None => true,
        }
    }

    /// Добавляет ли язык что-нибудь к общим инструментам.
    pub fn is_used(&self) -> bool {
        self.bsl.is_some()
    }

    /// Данные для нового индекса; `None` — прежние годятся и для него. `language` — как в `open`.
    pub fn refreshed(
        &self,
        index: &Index,
        language: Option<&str>,
    ) -> Result<Option<Extra>, String> {
        let is_used = Extra::applies(index, language);
        let Some(bsl) = &self.bsl else {
            // Папка могла стать выгрузкой 1С уже после запуска.
            if is_used {
                return Ok(Some(Extra::open(index, index.root.as_str(), language)?));
            }
            return Ok(None);
        };
        if !is_used {
            return Ok(Some(Extra::empty()));
        }
        match bsl.refreshed(index) {
            Ok(Some(bsl)) => Ok(Some(Extra { bsl: Some(bsl) })),
            Ok(None) => Ok(None),
            Err(error) => Err(not_built(&error)),
        }
    }

    /// Места, от которых данные зависят, а обход папки их не видит. Относятся к состоянию, по
    /// которому данные построены или сверены последний раз.
    pub fn outside(&self, index: &Index) -> Option<Outside> {
        Some(self.bsl.as_ref()?.outside(index))
    }

    /// Слова процедур, по которым ищет `search_terms`.
    pub fn terms(&self) -> &[ProcedureTerms] {
        match &self.bsl {
            Some(bsl) => bsl.terms(),
            None => &[],
        }
    }

    /// Те же данные с другими словами процедур. `None` — у языка их нет.
    pub fn with_terms(&self, terms: &[ProcedureTerms]) -> Result<Option<Extra>, String> {
        let Some(bsl) = &self.bsl else {
            return Ok(None);
        };
        match bsl.with_terms(terms) {
            Ok(bsl) => Ok(Some(Extra { bsl: Some(bsl) })),
            Err(error) => Err(not_built(&error)),
        }
    }

    /// Те же данные со словами, которые `enrich` в другом процессе записал в папку индекса.
    /// `None` — новых слов там нет. `index` — тот, к которому эти данные.
    pub fn with_new_words(&self, index: &Index) -> Result<Option<Extra>, String> {
        let Some(bsl) = &self.bsl else {
            return Ok(None);
        };
        match bsl.with_new_words(index) {
            Ok(Some(bsl)) => Ok(Some(Extra { bsl: Some(bsl) })),
            Ok(None) => Ok(None),
            Err(error) => Err(not_built(&error)),
        }
    }

    /// Те же данные, которые сохранятся одним файлом, без следов прежних состояний.
    pub fn whole(self) -> Result<Extra, String> {
        let Some(bsl) = &self.bsl else {
            return Ok(self);
        };
        match bsl.whole() {
            Ok(bsl) => Ok(Extra { bsl: Some(bsl) }),
            Err(error) => Err(not_built(&error)),
        }
    }

    /// Сохраняет данные рядом с индексом. Вызывает только владелец блокировки.
    pub fn save(&mut self, index: &Index) -> io::Result<()> {
        let Some(bsl) = &mut self.bsl else {
            return Ok(());
        };
        let outcome = bsl.save(index);
        if let Some(warning) = bsl.take_warning() {
            log::error(format!("[{}] {warning}", index.root));
        }
        outcome
    }

    /// Ответ инструмента языка; `None` — отвечают общие инструменты.
    pub fn call(
        &self,
        alias: &str,
        index: &Index,
        name: &str,
        args: &Json,
        limits: &Limits,
    ) -> Option<Reply> {
        ci_bsl::call(alias, index, self.bsl.as_ref()?, name, args, limits)
    }

    /// Знание о вызовах для общих инструментов и git. `index` — тот, к которому эти данные.
    pub fn bindings<'a>(&'a self, alias: &'a str, index: &'a Index) -> Bound<'a> {
        match &self.bsl {
            Some(bsl) => Bound::Bsl(Box::new(bsl.bindings(alias, index))),
            None => Bound::Nothing(NoBindings),
        }
    }

    /// Модули конфигурации 1С для git.
    pub fn modules(&self) -> &[MetadataModule] {
        match &self.bsl {
            Some(bsl) => bsl.modules(),
            None => &[],
        }
    }
}
