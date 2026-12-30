//! Описания инструментов слово в слово как в оригинале: имя, описание, схема входа.

/// По возрастанию имени.
pub const TOOLS: [(&str, &str, &str); 6] = [
    (
        "git_changed_files",
        r#"Изменённые git-файлы между двумя снимками (from/to — ревизия или локальная дата; to по умолчанию HEAD, без from диапазон пуст; tz — смещение для дат, по умолчанию локальный пояс). path_glob — glob по индексному пути. limit — максимум файлов (default 200). Возвращает статусы (A/M/D/R/C, T считается M), insertions/deletions (бинарные — 0 и binary=true), old_path для переименований, files_changed и суммы после фильтра до обрезки, empty_range для совпавших хешей, truncated и hint при обрезке."#,
        r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "properties": {
    "from": {
      "description": "Нижняя граница диапазона: ревизия или локальная дата. Без `from`\nдиапазон пуст (снимок сравнивается сам с собой).",
      "type": [
        "string",
        "null"
      ]
    },
    "limit": {
      "description": "Максимум файлов в ответе (default 200).",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "offset": {
      "description": "Сколько записей пропустить. Для следующей страницы бери готовый вызов из\n`page.next_call` ответа.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "path_glob": {
      "description": "Glob по индексному пути, сужающий список изменений.",
      "type": [
        "string",
        "null"
      ]
    },
    "repo": {
      "description": "ОБЯЗАТЕЛЕН. Алиас репозитория; git-слой должен быть включён.",
      "type": "string"
    },
    "to": {
      "description": "Верхняя граница диапазона: ревизия или локальная дата. По умолчанию HEAD.",
      "type": [
        "string",
        "null"
      ]
    },
    "tz": {
      "description": "Часовой пояс для дат без смещения: `+03:00` (или `UTC`). Не задан —\nлокальный пояс исполняющей машины.",
      "type": [
        "string",
        "null"
      ]
    }
  },
  "required": [
    "repo"
  ],
  "type": "object"
}"#,
    ),
    (
        "git_changed_functions",
        r#"Изменённые процедуры и функции между двумя снимками git (from/to — ревизия или локальная дата; to по умолчанию HEAD, без from диапазон пуст; tz — смещение для дат). Строки diff сопоставляются с объявлениями обеих сторон, разобранными из ревизий from и to: change = added | deleted | modified, строки новой (line_start/line_end) и старой (old_line_start/old_line_end) стороны, old_path у переименованного файла. Переименование процедуры видно как deleted + added; одноимённые процедуры разных модулей различаются по path. changes_outside_functions — ханки вне объявлений, files_skipped — файлы без разборщика или с двоичным содержимым. path_glob — glob по индексному пути, limit — максимум процедур (default 100); разбираются первые 300 изменённых файлов, остальное отмечает files_truncated. include_entry_points=true (1С) добавляет entry_points: ограниченный обход вверх (max_depth, default 3, максимум 6) по прямым вызовам с подтверждённым адресом текущего индекса до привязок платформы (события и команды форм, подписки, обработчики по соглашению); признаки depth_exhausted, nodes_capped, starts_truncated (стартовых процедур больше 100), incomplete, unconfirmed_bindings. Динамические вызовы в графе не видны: отсутствие пути не доказывает недостижимость."#,
        r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "properties": {
    "files_offset": {
      "description": "С какого изменённого файла продолжать, когда их больше 300. Значение берётся из\n`page.next_call`.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "from": {
      "description": "Нижняя граница диапазона: ревизия или локальная дата. Без `from`\nдиапазон пуст.",
      "type": [
        "string",
        "null"
      ]
    },
    "include_entry_points": {
      "description": "Добавить обход вверх к подтверждённым точкам входа (только 1С).",
      "type": [
        "boolean",
        "null"
      ]
    },
    "limit": {
      "description": "Максимум процедур в ответе (default 100). `functions_total` и\n`by_change` считаются до обрезки по разобранным файлам (не больше 300 за вызов,\nиначе `files_truncated`; остальные — по `page.next_call`).",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "max_depth": {
      "description": "Глубина обхода к точкам входа (default 3, не больше 6).",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "max_nodes": {
      "description": "Общий бюджет обхода (default и максимум 500 узлов).",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "offset": {
      "description": "Сколько записей пропустить. Для следующей страницы бери готовый вызов из\n`page.next_call` ответа.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "path_glob": {
      "description": "Glob по индексному пути, сужающий список файлов.",
      "type": [
        "string",
        "null"
      ]
    },
    "repo": {
      "description": "ОБЯЗАТЕЛЕН. Алиас репозитория; git-слой должен быть включён.",
      "type": "string"
    },
    "to": {
      "description": "Верхняя граница диапазона: ревизия или локальная дата. По умолчанию HEAD.",
      "type": [
        "string",
        "null"
      ]
    },
    "tz": {
      "description": "Часовой пояс для дат без смещения: `+03:00` (или `UTC`). Не задан —\nлокальный пояс исполняющей машины.",
      "type": [
        "string",
        "null"
      ]
    }
  },
  "required": [
    "repo"
  ],
  "type": "object"
}"#,
    ),
    (
        "git_changes_by_object",
        r#"Изменения git, сгруппированные по объектам метаданных 1С. from/to — ревизия или локальная дата (to по умолчанию HEAD), limit — максимум объектов (default 100), include_files — отдавать пути внутри объектов (default false). Объект берётся из metadata_modules (code_path от корня индекса, записи под REPO_DEFAULT), иначе разбирается раскладка base/<Категория>/<Имя>/…, extensions/<Имя>/… и External/<Имя>/…; неизвестные пути — ungrouped. meta_type выводится из известной категории (для metadata_modules — по первой части имени, у модулей форм это тип владельца). tz — смещение для дат, по умолчанию локальный пояс. totals и objects_total всегда полные; paths помечаются paths_truncated."#,
        r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "properties": {
    "from": {
      "description": "Нижняя граница диапазона: ревизия или локальная дата.",
      "type": [
        "string",
        "null"
      ]
    },
    "include_files": {
      "description": "Отдавать пути файлов внутри объектов (default false).",
      "type": [
        "boolean",
        "null"
      ]
    },
    "limit": {
      "description": "Максимум объектов в ответе (default 100). `totals` и `objects_total`\nвсегда полные.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "offset": {
      "description": "Сколько записей пропустить. Для следующей страницы бери готовый вызов из\n`page.next_call` ответа.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "repo": {
      "description": "ОБЯЗАТЕЛЕН. Алиас репозитория; git-слой должен быть включён.",
      "type": "string"
    },
    "to": {
      "description": "Верхняя граница диапазона: ревизия или локальная дата. По умолчанию HEAD.",
      "type": [
        "string",
        "null"
      ]
    },
    "tz": {
      "description": "Часовой пояс для дат без смещения: `+03:00` (или `UTC`). Не задан —\nлокальный пояс исполняющей машины.",
      "type": [
        "string",
        "null"
      ]
    }
  },
  "required": [
    "repo"
  ],
  "type": "object"
}"#,
    ),
    (
        "git_diff",
        r#"Unified diff одного файла между двумя снимками. ОБЯЗАТЕЛЕН буквальный path от корня индекса (from/to — ревизия или локальная дата, to по умолчанию HEAD; tz — смещение для дат, по умолчанию локальный пояс). context_lines — контекст (default 3), max_chars — предел патча (default 20000). Возвращает status, insertions, deletions, patch; для переименования в патч входят обе стороны, бинарное содержимое не декодируется (binary=true, patch пуст). Отсутствующий в обоих снимках путь — ошибка, неизменённый — пустой patch и status=unchanged."#,
        r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "properties": {
    "context_lines": {
      "description": "Контекст unified diff (default 3).",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "from": {
      "description": "Нижняя граница диапазона: ревизия или локальная дата.",
      "type": [
        "string",
        "null"
      ]
    },
    "max_chars": {
      "description": "Предел длины патча в Unicode-символах (default 20000).",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "offset": {
      "description": "Сколько знаков текста пропустить. Для следующей страницы бери готовый вызов из\n`page.next_call` ответа.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "path": {
      "description": "ОБЯЗАТЕЛЕН. Буквальный путь от корня индекса.",
      "type": "string"
    },
    "repo": {
      "description": "ОБЯЗАТЕЛЕН. Алиас репозитория; git-слой должен быть включён.",
      "type": "string"
    },
    "to": {
      "description": "Верхняя граница диапазона: ревизия или локальная дата. По умолчанию HEAD.",
      "type": [
        "string",
        "null"
      ]
    },
    "tz": {
      "description": "Часовой пояс для дат без смещения: `+03:00` (или `UTC`). Не задан —\nлокальный пояс исполняющей машины.",
      "type": [
        "string",
        "null"
      ]
    }
  },
  "required": [
    "repo",
    "path"
  ],
  "type": "object"
}"#,
    ),
    (
        "git_log",
        r#"История git-коммитов репозитория. ОБЯЗАТЕЛЕН repo (git-слой включается git = true в daemon.toml). rev — хеш/ветка/тег/локальная дата (YYYY-MM-DD, YYYY-MM-DD HH:MM, YYYY-MM-DDTHH:MM), по умолчанию HEAD; tz — смещение для дат (`+03:00` или `UTC`), по умолчанию локальный пояс. path — буквальный путь от корня индекса. limit — максимум коммитов (default 20), total считается по всей подходящей истории. Возвращает {rev: {input,resolved_hash,hash,date,subject,resolved_as,timezone,resolved_at}, commits:[{hash,short,date,author,subject}], shown,total,limit,truncated,hint?}."#,
        r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "properties": {
    "limit": {
      "description": "Максимум коммитов в ответе (default 20). `total` считается по всей\nподходящей истории до обрезки.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "offset": {
      "description": "Сколько записей пропустить. Для следующей страницы бери готовый вызов из\n`page.next_call` ответа.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "path": {
      "description": "Буквальный путь от корня индекса. Ограничивает историю одним файлом\nили каталогом.",
      "type": [
        "string",
        "null"
      ]
    },
    "repo": {
      "description": "ОБЯЗАТЕЛЕН. Алиас репозитория (из --path alias=dir при запуске сервера).\nGit-слой должен быть включён: `git = true` в [[paths]] daemon.toml.",
      "type": "string"
    },
    "rev": {
      "description": "Ревизия: хеш, ветка, тег или локальная дата (`YYYY-MM-DD`,\n`YYYY-MM-DD HH:MM`, `YYYY-MM-DDTHH:MM`). По умолчанию HEAD.",
      "type": [
        "string",
        "null"
      ]
    },
    "tz": {
      "description": "Часовой пояс для дат без смещения: `+03:00` (или `UTC`). Не задан —\nлокальный пояс исполняющей машины.",
      "type": [
        "string",
        "null"
      ]
    }
  },
  "required": [
    "repo"
  ],
  "type": "object"
}"#,
    ),
    (
        "git_show_file",
        r#"Историческое содержимое файла из git (show <rev>:<path>). ОБЯЗАТЕЛЕН буквальный path от корня индекса; rev — хеш/ветка/тег/локальная дата (по умолчанию HEAD); tz — смещение для дат, по умолчанию локальный пояс. Диапазон строк line_start/line_end — 1-based inclusive; lines_total считается по файлу до диапазона и обрезки. max_chars — предел содержимого (default 20000). Каталог, отсутствующий путь и бинарное/недекодируемое содержимое — структурированная ошибка; при обрезке truncated=true и hint."#,
        r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "properties": {
    "line_end": {
      "description": "Конец диапазона строк, 1-based inclusive (default — конец файла).",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "line_start": {
      "description": "Начало диапазона строк, 1-based inclusive (default 1).",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "max_chars": {
      "description": "Предел длины содержимого в Unicode-символах (default 20000).",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "offset": {
      "description": "Сколько знаков текста пропустить. Для следующей страницы бери готовый вызов из\n`page.next_call` ответа.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "path": {
      "description": "ОБЯЗАТЕЛЕН. Буквальный путь от корня индекса.",
      "type": "string"
    },
    "repo": {
      "description": "ОБЯЗАТЕЛЕН. Алиас репозитория; git-слой должен быть включён.",
      "type": "string"
    },
    "rev": {
      "description": "Ревизия: хеш, ветка, тег или локальная дата. По умолчанию HEAD.",
      "type": [
        "string",
        "null"
      ]
    },
    "tz": {
      "description": "Часовой пояс для дат без смещения: `+03:00` (или `UTC`). Не задан —\nлокальный пояс исполняющей машины.",
      "type": [
        "string",
        "null"
      ]
    }
  },
  "required": [
    "repo",
    "path"
  ],
  "type": "object"
}"#,
    ),
];
