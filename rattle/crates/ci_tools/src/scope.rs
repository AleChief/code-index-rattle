//! Пределы и расход одного вызова: просмотренные файлы, байты и найденные строки.
//!
//! Сжатых байтов в порте нет: содержимое лежит в памяти как есть. Расход `compressed`
//! бывает только у поиска, часть которого выполнил оригинал на другой машине.

use crate::json::{count, object};
use ci_json::Json;
use std::time::Instant;

pub const NO_LIMIT: usize = usize::MAX;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budget {
    pub files: usize,
    pub compressed: usize,
    pub bytes: usize,
    pub matches: usize,
}

impl Budget {
    pub fn unlimited() -> Budget {
        Budget {
            files: NO_LIMIT,
            compressed: NO_LIMIT,
            bytes: NO_LIMIT,
            matches: NO_LIMIT,
        }
    }

    /// Проход по противоположной категории файлов.
    pub fn other_category() -> Budget {
        Budget {
            files: 256,
            compressed: 8 * 1024 * 1024,
            bytes: 8 * 1024 * 1024,
            matches: 20,
        }
    }

    /// Общий предел поиска по нескольким репозиториям.
    pub fn multi_repo() -> Budget {
        Budget {
            files: 4096,
            compressed: 64 * 1024 * 1024,
            bytes: 64 * 1024 * 1024,
            matches: NO_LIMIT,
        }
    }

    /// Проверка шапок на один ответ.
    pub fn headers() -> Budget {
        Budget {
            files: 100,
            compressed: 256 * 1024,
            bytes: 256 * 1024,
            matches: NO_LIMIT,
        }
    }
}

/// Почему проход остановился раньше конца.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    Files,
    CompressedBytes,
    UncompressedBytes,
    Matches,
    Cancelled,
    ResponseBytes,
    /// Другая машина не ответила, и сколько она успела просмотреть, неизвестно.
    RemoteUsageUnknown,
}

impl Stop {
    pub fn as_str(self) -> &'static str {
        match self {
            Stop::Files => "files",
            Stop::CompressedBytes => "compressed_bytes",
            Stop::UncompressedBytes => "uncompressed_bytes",
            Stop::Matches => "matches",
            Stop::Cancelled => "cancelled",
            Stop::ResponseBytes => "response_bytes",
            Stop::RemoteUsageUnknown => "remote_usage_unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Usage {
    pub files: usize,
    pub compressed: usize,
    pub bytes: usize,
    pub matches: usize,
    pub stopped: Option<Stop>,
    pub unreadable: usize,
    pub oversize: usize,
}

impl Usage {
    pub fn complete(&self) -> bool {
        self.stopped.is_none() && self.unreadable == 0 && self.oversize == 0
    }

    pub fn reason(&self) -> Json {
        match self.stopped {
            Some(stop) => Json::text(stop.as_str()),
            None => Json::Null,
        }
    }

    pub fn to_json(&self) -> Json {
        object(vec![
            ("files", count(self.files)),
            ("compressed_bytes", count(self.compressed)),
            ("uncompressed_bytes", count(self.bytes)),
            ("matches", count(self.matches)),
            ("complete", Json::Bool(self.complete())),
            ("stop_reason", self.reason()),
            ("unreadable", count(self.unreadable)),
            ("oversize", count(self.oversize)),
        ])
    }

    pub fn add(&mut self, other: &Usage) {
        // Числа другой машины не обязаны быть разумными.
        self.files = self.files.saturating_add(other.files);
        self.compressed = self.compressed.saturating_add(other.compressed);
        self.bytes = self.bytes.saturating_add(other.bytes);
        self.matches = self.matches.saturating_add(other.matches);
        self.unreadable = self.unreadable.saturating_add(other.unreadable);
        self.oversize = self.oversize.saturating_add(other.oversize);
        if other.stopped.is_some() {
            self.stopped = other.stopped;
        }
    }
}

fn rest(budget: &Budget, usage: &Usage) -> Budget {
    Budget {
        files: budget.files.saturating_sub(usage.files),
        compressed: budget.compressed.saturating_sub(usage.compressed),
        bytes: budget.bytes.saturating_sub(usage.bytes),
        matches: NO_LIMIT,
    }
}

/// Прошёл ли срок; `None` — срока нет.
pub fn is_past(deadline: Option<Instant>) -> bool {
    match deadline {
        Some(deadline) => Instant::now() >= deadline,
        None => false,
    }
}

/// Общий расход вызова. У набора репозиториев он один на всех.
#[derive(Debug, Clone)]
pub struct Scope {
    pub budget: Budget,
    /// Предел проверки шапок.
    pub header_budget: Budget,
    pub usage: Usage,
    pub header_usage: Usage,
    /// Предел находок, заданный снаружи (набор репозиториев).
    pub limit: Option<usize>,
    pub response_bytes: usize,
    /// Файлы, от которых зависит ответ: в наборе их перечень занимает место в пределе.
    pub dependent: Vec<usize>,
    /// После этого времени проход останавливается с тем, что нашёл.
    pub deadline: Option<Instant>,
}

impl Scope {
    /// Обычный вызов по одному репозиторию.
    pub fn single() -> Scope {
        Scope {
            budget: Budget::unlimited(),
            header_budget: Budget::headers(),
            usage: Usage::default(),
            header_usage: Usage::default(),
            limit: None,
            response_bytes: NO_LIMIT,
            dependent: Vec::new(),
            deadline: None,
        }
    }

    /// Обычный вызов со сроком.
    pub fn until(deadline: Option<Instant>) -> Scope {
        Scope {
            deadline,
            ..Scope::single()
        }
    }

    pub fn multi(limit: usize) -> Scope {
        Scope {
            budget: Budget::multi_repo(),
            limit: Some(limit),
            ..Scope::single()
        }
    }

    /// Остаток общего предела, но не больше запрошенного.
    pub fn remaining(&self, wanted: Budget) -> Budget {
        if self.usage.stopped == Some(Stop::RemoteUsageUnknown) {
            return Budget {
                files: 0,
                compressed: 0,
                bytes: 0,
                matches: wanted.matches,
            };
        }
        let left = rest(&self.budget, &self.usage);
        Budget {
            files: wanted.files.min(left.files),
            compressed: wanted.compressed.min(left.compressed),
            bytes: wanted.bytes.min(left.bytes),
            matches: wanted.matches,
        }
    }

    pub fn is_late(&self) -> bool {
        is_past(self.deadline)
    }

    /// Не успел ли инструмент закончить: ответ неполный.
    pub fn is_cut(&self) -> bool {
        self.usage.stopped == Some(Stop::Cancelled)
    }

    /// Остаток предела на проверку шапок.
    pub fn remaining_headers(&self) -> Budget {
        rest(&self.header_budget, &self.header_usage)
    }

    /// Учитывает проход: его расход и файлы, которые он смотрел.
    pub fn record(&mut self, usage: &Usage, files: &[usize]) {
        self.usage.add(usage);
        self.dependent.extend_from_slice(files);
    }

    pub fn response_bytes(&self, default: usize) -> usize {
        self.response_bytes.min(default)
    }
}

/// Пределы ответа: в оригинале их задаёт конфигурация сервера.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limits {
    /// Размер ответа в байтах; 0 — без предела.
    pub response_bytes: usize,
    /// Больше этого клиент запросить не может.
    pub response_bytes_hard: usize,
    /// Тело функции или класса длиннее отдаётся частями; 0 — всегда целиком.
    pub body_chars: usize,
    /// Инструменты 1С, у которых слишком длинные списки укорачиваются (`[cap].cap_tools`).
    pub cut_lists: Vec<String>,
    /// Срок вызова: после него ответа не ждут, и долгий поиск должен остановиться сам.
    pub deadline: Option<Instant>,
}

impl Limits {
    /// Значения оригинала по умолчанию.
    pub fn standard() -> Limits {
        Limits {
            response_bytes: 48_000,
            response_bytes_hard: 192_000,
            body_chars: 15_000,
            cut_lists: Limits::cut_by_default(),
            deadline: None,
        }
    }

    /// Те же пределы для вызова со сроком.
    pub fn until(&self, deadline: Option<Instant>) -> Limits {
        Limits {
            deadline,
            ..self.clone()
        }
    }

    pub fn cut_by_default() -> Vec<String> {
        let names = [
            "bsl_sql",
            "find_references",
            "get_register_writers",
            "posting_map",
        ];
        names.iter().map(|name| name.to_string()).collect()
    }

    pub fn cuts_lists_of(&self, tool: &str) -> bool {
        self.cut_lists.iter().any(|name| name == tool)
    }

    /// Предел одного ответа: запрос клиента, но не выше потолка.
    pub fn for_request(&self, asked: Option<usize>) -> usize {
        match asked {
            None | Some(0) => self.response_bytes,
            Some(asked) => ci_proved::bound_size(asked, 0, self.response_bytes_hard),
        }
    }
}
