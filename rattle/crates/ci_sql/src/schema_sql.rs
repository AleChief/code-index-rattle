//! Схема index.db оригинала: строки `sqlite_master` в исходном порядке.
//! Из текста объявлений `schema.rs` берёт столбцы, поэтому он здесь дословно.

/// Вид, имя, таблица, объявление. Пустое объявление — NULL.
pub const ENTRIES: &[(&str, &str, &str, &str)] = &[
    (
        "table",
        "files",
        "files",
        "CREATE TABLE files (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    path         TEXT    NOT NULL UNIQUE,
    content_hash TEXT    NOT NULL,
    language     TEXT    NOT NULL,
    lines_total  INTEGER NOT NULL DEFAULT 0,
    indexed_at   TEXT    NOT NULL DEFAULT (datetime('now')),
    mtime        INTEGER,
    file_size    INTEGER
)",
    ),
    ("index", "sqlite_autoindex_files_1", "files", ""),
    (
        "table",
        "sqlite_sequence",
        "sqlite_sequence",
        "CREATE TABLE sqlite_sequence(name,seq)",
    ),
    (
        "table",
        "functions",
        "functions",
        "CREATE TABLE functions (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    file_id        INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    name           TEXT    NOT NULL,
    qualified_name TEXT,
    line_start     INTEGER NOT NULL DEFAULT 0,
    line_end       INTEGER NOT NULL DEFAULT 0,
    args           TEXT,
    return_type    TEXT,
    docstring      TEXT,
    body           TEXT    NOT NULL DEFAULT '',
    is_async       INTEGER NOT NULL DEFAULT 0,
    node_hash      TEXT    NOT NULL DEFAULT '',
    override_type   TEXT,
    override_target TEXT
)",
    ),
    (
        "table",
        "classes",
        "classes",
        "CREATE TABLE classes (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    file_id    INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    name       TEXT    NOT NULL,
    line_start INTEGER NOT NULL DEFAULT 0,
    line_end   INTEGER NOT NULL DEFAULT 0,
    bases      TEXT,
    docstring  TEXT,
    body       TEXT    NOT NULL DEFAULT '',
    node_hash  TEXT    NOT NULL DEFAULT ''
)",
    ),
    (
        "table",
        "imports",
        "imports",
        "CREATE TABLE imports (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    module  TEXT,
    name    TEXT,
    alias   TEXT,
    line    INTEGER NOT NULL DEFAULT 0,
    kind    TEXT    NOT NULL DEFAULT 'import'
)",
    ),
    (
        "table",
        "calls",
        "calls",
        "CREATE TABLE calls (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    caller  TEXT    NOT NULL,
    callee  TEXT    NOT NULL,
    line    INTEGER NOT NULL DEFAULT 0
)",
    ),
    (
        "table",
        "variables",
        "variables",
        "CREATE TABLE variables (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    name    TEXT    NOT NULL,
    value   TEXT,
    line    INTEGER NOT NULL DEFAULT 0
)",
    ),
    (
        "table",
        "fts_functions",
        "fts_functions",
        "CREATE VIRTUAL TABLE fts_functions USING fts5(
    name,
    qualified_name,
    docstring,
    body,
    content='functions',
    content_rowid='id'
)",
    ),
    (
        "table",
        "fts_functions_data",
        "fts_functions_data",
        "CREATE TABLE 'fts_functions_data'(id INTEGER PRIMARY KEY, block BLOB)",
    ),
    (
        "table",
        "fts_functions_idx",
        "fts_functions_idx",
        "CREATE TABLE 'fts_functions_idx'(segid, term, pgno, PRIMARY KEY(segid, term)) WITHOUT ROWID",
    ),
    (
        "table",
        "fts_functions_docsize",
        "fts_functions_docsize",
        "CREATE TABLE 'fts_functions_docsize'(id INTEGER PRIMARY KEY, sz BLOB)",
    ),
    (
        "table",
        "fts_functions_config",
        "fts_functions_config",
        "CREATE TABLE 'fts_functions_config'(k PRIMARY KEY, v) WITHOUT ROWID",
    ),
    (
        "table",
        "fts_classes",
        "fts_classes",
        "CREATE VIRTUAL TABLE fts_classes USING fts5(
    name,
    docstring,
    body,
    content='classes',
    content_rowid='id'
)",
    ),
    (
        "table",
        "fts_classes_data",
        "fts_classes_data",
        "CREATE TABLE 'fts_classes_data'(id INTEGER PRIMARY KEY, block BLOB)",
    ),
    (
        "table",
        "fts_classes_idx",
        "fts_classes_idx",
        "CREATE TABLE 'fts_classes_idx'(segid, term, pgno, PRIMARY KEY(segid, term)) WITHOUT ROWID",
    ),
    (
        "table",
        "fts_classes_docsize",
        "fts_classes_docsize",
        "CREATE TABLE 'fts_classes_docsize'(id INTEGER PRIMARY KEY, sz BLOB)",
    ),
    (
        "table",
        "fts_classes_config",
        "fts_classes_config",
        "CREATE TABLE 'fts_classes_config'(k PRIMARY KEY, v) WITHOUT ROWID",
    ),
    (
        "table",
        "fts_text_files",
        "fts_text_files",
        "CREATE VIRTUAL TABLE fts_text_files USING fts5(
    content,
    content=''
)",
    ),
    (
        "table",
        "fts_text_files_data",
        "fts_text_files_data",
        "CREATE TABLE 'fts_text_files_data'(id INTEGER PRIMARY KEY, block BLOB)",
    ),
    (
        "table",
        "fts_text_files_idx",
        "fts_text_files_idx",
        "CREATE TABLE 'fts_text_files_idx'(segid, term, pgno, PRIMARY KEY(segid, term)) WITHOUT ROWID",
    ),
    (
        "table",
        "fts_text_files_docsize",
        "fts_text_files_docsize",
        "CREATE TABLE 'fts_text_files_docsize'(id INTEGER PRIMARY KEY, sz BLOB)",
    ),
    (
        "table",
        "fts_text_files_config",
        "fts_text_files_config",
        "CREATE TABLE 'fts_text_files_config'(k PRIMARY KEY, v) WITHOUT ROWID",
    ),
    (
        "table",
        "file_contents",
        "file_contents",
        "CREATE TABLE file_contents (
            file_id      INTEGER PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
            content_blob BLOB,
            oversize     INTEGER NOT NULL DEFAULT 0
         )",
    ),
    (
        "table",
        "text_contents",
        "text_contents",
        "CREATE TABLE text_contents (
                file_id      INTEGER PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
                content_blob BLOB,
                oversize     INTEGER NOT NULL DEFAULT 0
             )",
    ),
    (
        "table",
        "index_state",
        "index_state",
        "CREATE TABLE index_state (
            key   TEXT PRIMARY KEY,
            value TEXT NOT NULL
        )",
    ),
    ("index", "sqlite_autoindex_index_state_1", "index_state", ""),
    (
        "table",
        "file_parse_issues",
        "file_parse_issues",
        "CREATE TABLE file_parse_issues (
            file_id      INTEGER PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
            reason       TEXT    NOT NULL,
            line         INTEGER,
            missing_json TEXT    NOT NULL DEFAULT '[]'
        )",
    ),
    (
        "table",
        "file_marks",
        "file_marks",
        "CREATE TABLE file_marks (
            file_id        INTEGER PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
            lossy          INTEGER NOT NULL DEFAULT 0,
            derived_line   INTEGER,
            derived_phrase TEXT
        )",
    ),
    (
        "index",
        "idx_functions_override",
        "functions",
        "CREATE INDEX idx_functions_override ON functions(override_target, name) WHERE override_type IS NOT NULL",
    ),
    (
        "table",
        "metadata_objects",
        "metadata_objects",
        "CREATE TABLE metadata_objects (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        repo TEXT NOT NULL,
        full_name TEXT NOT NULL,
        meta_type TEXT NOT NULL,
        name TEXT NOT NULL,
        synonym TEXT,
        attributes_json TEXT,
        -- Подписи синонима по языкам: JSON-объект «код языка → текст» (#123).
        -- NULL — подписей нет либо индекс собран версией без этой колонки.
        -- Основной synonym не меняется: он по-прежнему ru-представление.
        synonyms_json TEXT,
        -- Владелец объекта в multi-config выгрузке: '' — базовая конфигурация
        -- (или объект расширения с ObjectBelonging=Adopted, т.е. заимствованный
        -- из базовой); 'Extensions/<EF_X>' — собственный (Native) объект
        -- расширения. Нужен для diff-удаления перечня по владельцу, когда
        -- Configuration.xml перестаёт быть триггером полного пересбора.
        sub_config TEXT NOT NULL DEFAULT '',
        -- full_name_key = lower(full_name): регистронезависимый резолв имени на
        -- входе объектных инструментов (SQLite lower() кириллицу не берёт —
        -- считаем в Rust, как у to_object_key). Без него запрос с иным
        -- регистром отвечал молчаливым нулём вместо данных объекта.
        full_name_key TEXT NOT NULL DEFAULT '',
        UNIQUE(repo, full_name)
    )",
    ),
    (
        "index",
        "sqlite_autoindex_metadata_objects_1",
        "metadata_objects",
        "",
    ),
    (
        "index",
        "idx_metadata_objects_repo",
        "metadata_objects",
        "CREATE INDEX idx_metadata_objects_repo ON metadata_objects(repo)",
    ),
    (
        "index",
        "idx_metadata_objects_meta_type",
        "metadata_objects",
        "CREATE INDEX idx_metadata_objects_meta_type ON metadata_objects(repo, meta_type)",
    ),
    (
        "index",
        "idx_metadata_objects_name",
        "metadata_objects",
        "CREATE INDEX idx_metadata_objects_name ON metadata_objects(name)",
    ),
    (
        "index",
        "idx_mo_full_key",
        "metadata_objects",
        "CREATE INDEX idx_mo_full_key ON metadata_objects(repo, full_name_key)",
    ),
    (
        "table",
        "config_manifest",
        "config_manifest",
        "CREATE TABLE config_manifest (
        repo TEXT NOT NULL,
        area TEXT NOT NULL,
        full_name TEXT NOT NULL,
        config_version TEXT NOT NULL DEFAULT '',
        PRIMARY KEY (repo, area, full_name)
    ) WITHOUT ROWID",
    ),
    (
        "index",
        "idx_config_manifest_full_name",
        "config_manifest",
        "CREATE INDEX idx_config_manifest_full_name ON config_manifest(repo, full_name)",
    ),
    (
        "table",
        "metadata_forms",
        "metadata_forms",
        "CREATE TABLE metadata_forms (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        repo TEXT NOT NULL,
        owner_full_name TEXT NOT NULL,
        form_name TEXT NOT NULL,
        handlers_json TEXT,
        source_paths_json TEXT NOT NULL DEFAULT '[]',
        parse_errors_json TEXT,
        UNIQUE(repo, owner_full_name, form_name)
    )",
    ),
    (
        "index",
        "sqlite_autoindex_metadata_forms_1",
        "metadata_forms",
        "",
    ),
    (
        "index",
        "idx_metadata_forms_repo",
        "metadata_forms",
        "CREATE INDEX idx_metadata_forms_repo ON metadata_forms(repo)",
    ),
    (
        "index",
        "idx_metadata_forms_owner",
        "metadata_forms",
        "CREATE INDEX idx_metadata_forms_owner ON metadata_forms(repo, owner_full_name)",
    ),
    (
        "table",
        "event_subscriptions",
        "event_subscriptions",
        "CREATE TABLE event_subscriptions (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        repo TEXT NOT NULL,
        name TEXT NOT NULL,
        event TEXT NOT NULL,
        handler_module TEXT NOT NULL,
        handler_proc TEXT NOT NULL,
        sources_json TEXT,
        owner TEXT NOT NULL DEFAULT '',
        source_path TEXT NOT NULL DEFAULT '',
        type_sets_json TEXT NOT NULL DEFAULT '[]',
        warnings_json TEXT NOT NULL DEFAULT '[]',
        -- 1 — подписка основной конфигурации, заимствованная расширением
        -- (ObjectBelonging=Adopted): строка несёт добавленные расширением
        -- источники, событие и обработчик пусты — их задаёт основная конфигурация.
        adopted INTEGER NOT NULL DEFAULT 0,
        UNIQUE(repo, owner, name)
    )",
    ),
    (
        "index",
        "sqlite_autoindex_event_subscriptions_1",
        "event_subscriptions",
        "",
    ),
    (
        "index",
        "idx_event_subscriptions_repo",
        "event_subscriptions",
        "CREATE INDEX idx_event_subscriptions_repo ON event_subscriptions(repo)",
    ),
    (
        "index",
        "idx_event_subscriptions_handler",
        "event_subscriptions",
        "CREATE INDEX idx_event_subscriptions_handler ON event_subscriptions(repo, handler_module, handler_proc)",
    ),
    (
        "index",
        "idx_event_subscriptions_path",
        "event_subscriptions",
        "CREATE INDEX idx_event_subscriptions_path ON event_subscriptions(repo, source_path)",
    ),
    (
        "table",
        "subscription_defined_types",
        "subscription_defined_types",
        "CREATE TABLE subscription_defined_types (
        repo TEXT NOT NULL,
        owner TEXT NOT NULL,
        name TEXT NOT NULL,
        types_json TEXT NOT NULL,
        PRIMARY KEY(repo, owner, name)
    )",
    ),
    (
        "index",
        "sqlite_autoindex_subscription_defined_types_1",
        "subscription_defined_types",
        "",
    ),
    (
        "table",
        "proc_call_graph",
        "proc_call_graph",
        "CREATE TABLE proc_call_graph (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        repo TEXT NOT NULL,
        caller_proc_key TEXT NOT NULL,
        callee_proc_name TEXT NOT NULL,
        callee_proc_key TEXT,
        call_type TEXT NOT NULL,
        UNIQUE(repo, caller_proc_key, callee_proc_name, call_type)
    )",
    ),
    (
        "index",
        "sqlite_autoindex_proc_call_graph_1",
        "proc_call_graph",
        "",
    ),
    (
        "table",
        "metadata_modules",
        "metadata_modules",
        "CREATE TABLE metadata_modules (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        repo TEXT NOT NULL,
        full_name TEXT NOT NULL,
        object_name TEXT NOT NULL,
        module_type TEXT NOT NULL,
        object_id TEXT NOT NULL,
        property_id TEXT NOT NULL,
        config_version TEXT,
        code_path TEXT,
        extension_name TEXT,
        UNIQUE(repo, full_name, extension_name)
    )",
    ),
    (
        "index",
        "sqlite_autoindex_metadata_modules_1",
        "metadata_modules",
        "",
    ),
    (
        "index",
        "idx_mm_repo",
        "metadata_modules",
        "CREATE INDEX idx_mm_repo ON metadata_modules(repo)",
    ),
    (
        "index",
        "idx_mm_object_name",
        "metadata_modules",
        "CREATE INDEX idx_mm_object_name ON metadata_modules(repo, object_name)",
    ),
    (
        "index",
        "idx_mm_module_type",
        "metadata_modules",
        "CREATE INDEX idx_mm_module_type ON metadata_modules(repo, module_type)",
    ),
    (
        "index",
        "idx_mm_object_id",
        "metadata_modules",
        "CREATE INDEX idx_mm_object_id ON metadata_modules(object_id)",
    ),
    (
        "index",
        "idx_mm_extension",
        "metadata_modules",
        "CREATE INDEX idx_mm_extension ON metadata_modules(repo, extension_name)",
    ),
    (
        "index",
        "idx_mm_code_path",
        "metadata_modules",
        "CREATE INDEX idx_mm_code_path ON metadata_modules(repo, code_path)",
    ),
    (
        "table",
        "exported_procs",
        "exported_procs",
        "CREATE TABLE exported_procs (
        repo TEXT NOT NULL,
        path TEXT NOT NULL,
        name TEXT NOT NULL,
        kind TEXT NOT NULL,
        owner TEXT,
        folder TEXT,
        PRIMARY KEY (repo, path, name)
    )",
    ),
    (
        "index",
        "sqlite_autoindex_exported_procs_1",
        "exported_procs",
        "",
    ),
    (
        "index",
        "idx_ep_name",
        "exported_procs",
        "CREATE INDEX idx_ep_name ON exported_procs(repo, name)",
    ),
    (
        "index",
        "idx_ep_owner",
        "exported_procs",
        "CREATE INDEX idx_ep_owner ON exported_procs(repo, kind, owner, name)",
    ),
    (
        "index",
        "idx_ep_folder",
        "exported_procs",
        "CREATE INDEX idx_ep_folder ON exported_procs(repo, kind, folder, owner, name)",
    ),
    (
        "index",
        "idx_ep_path",
        "exported_procs",
        "CREATE INDEX idx_ep_path ON exported_procs(repo, path)",
    ),
    (
        "table",
        "procedure_enrichment",
        "procedure_enrichment",
        "CREATE TABLE procedure_enrichment (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        repo TEXT NOT NULL,
        proc_key TEXT NOT NULL,
        terms TEXT,
        signature TEXT,
        updated_at INTEGER NOT NULL DEFAULT 0,
        UNIQUE(repo, proc_key)
    )",
    ),
    (
        "index",
        "sqlite_autoindex_procedure_enrichment_1",
        "procedure_enrichment",
        "",
    ),
    (
        "index",
        "idx_pe_repo",
        "procedure_enrichment",
        "CREATE INDEX idx_pe_repo ON procedure_enrichment(repo)",
    ),
    (
        "index",
        "idx_pe_proc_key",
        "procedure_enrichment",
        "CREATE INDEX idx_pe_proc_key ON procedure_enrichment(repo, proc_key)",
    ),
    (
        "table",
        "fts_procedure_enrichment",
        "fts_procedure_enrichment",
        "CREATE VIRTUAL TABLE fts_procedure_enrichment USING fts5(
        terms,
        content='procedure_enrichment',
        content_rowid='id',
        tokenize='trigram'
    )",
    ),
    (
        "table",
        "fts_procedure_enrichment_data",
        "fts_procedure_enrichment_data",
        "CREATE TABLE 'fts_procedure_enrichment_data'(id INTEGER PRIMARY KEY, block BLOB)",
    ),
    (
        "table",
        "fts_procedure_enrichment_idx",
        "fts_procedure_enrichment_idx",
        "CREATE TABLE 'fts_procedure_enrichment_idx'(segid, term, pgno, PRIMARY KEY(segid, term)) WITHOUT ROWID",
    ),
    (
        "table",
        "fts_procedure_enrichment_docsize",
        "fts_procedure_enrichment_docsize",
        "CREATE TABLE 'fts_procedure_enrichment_docsize'(id INTEGER PRIMARY KEY, sz BLOB)",
    ),
    (
        "table",
        "fts_procedure_enrichment_config",
        "fts_procedure_enrichment_config",
        "CREATE TABLE 'fts_procedure_enrichment_config'(k PRIMARY KEY, v) WITHOUT ROWID",
    ),
    (
        "table",
        "embedding_meta",
        "embedding_meta",
        "CREATE TABLE embedding_meta (
        key TEXT PRIMARY KEY,
        value TEXT NOT NULL,
        updated_at INTEGER NOT NULL DEFAULT (CAST(strftime('%s','now') AS INTEGER))
    )",
    ),
    (
        "index",
        "sqlite_autoindex_embedding_meta_1",
        "embedding_meta",
        "",
    ),
    (
        "table",
        "data_links",
        "data_links",
        "CREATE TABLE data_links (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        repo TEXT NOT NULL,
        from_object TEXT NOT NULL,
        from_path TEXT NOT NULL,
        to_object TEXT NOT NULL,
        link_kind TEXT NOT NULL,
        is_composite INTEGER NOT NULL DEFAULT 0,
        is_universal INTEGER NOT NULL DEFAULT 0,
        -- to_object_key = lower(to_object): регистронезависимый реверс-поиск по
        -- кириллице (SQLite lower() её не берёт — считаем в Rust), используется
        -- find_references.data_refs. Заполняется при наполнении data_links.
        to_object_key TEXT NOT NULL DEFAULT '',
        UNIQUE(repo, from_object, from_path, to_object)
    )",
    ),
    ("index", "sqlite_autoindex_data_links_1", "data_links", ""),
    (
        "index",
        "idx_dl_from",
        "data_links",
        "CREATE INDEX idx_dl_from ON data_links(repo, from_object)",
    ),
    (
        "index",
        "idx_dl_to",
        "data_links",
        "CREATE INDEX idx_dl_to ON data_links(repo, to_object)",
    ),
    (
        "index",
        "idx_dl_to_key",
        "data_links",
        "CREATE INDEX idx_dl_to_key ON data_links(repo, to_object_key)",
    ),
    (
        "table",
        "direct_edge_files",
        "direct_edge_files",
        "CREATE TABLE direct_edge_files (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        repo TEXT NOT NULL,
        caller TEXT NOT NULL,
        callee TEXT NOT NULL,
        source_file TEXT NOT NULL,
        UNIQUE(repo, caller, callee, source_file)
    )",
    ),
    (
        "index",
        "sqlite_autoindex_direct_edge_files_1",
        "direct_edge_files",
        "",
    ),
    (
        "table",
        "module_variable_users",
        "module_variable_users",
        "CREATE TABLE module_variable_users (
        repo TEXT NOT NULL,
        file TEXT NOT NULL,
        caller TEXT NOT NULL,
        qualifier TEXT NOT NULL,
        literal TEXT NOT NULL,
        variable TEXT NOT NULL,
        UNIQUE(repo, file, caller, qualifier, literal, variable)
    )",
    ),
    (
        "index",
        "sqlite_autoindex_module_variable_users_1",
        "module_variable_users",
        "",
    ),
    (
        "table",
        "module_variable_state",
        "module_variable_state",
        "CREATE TABLE module_variable_state (
        repo TEXT NOT NULL,
        kind TEXT NOT NULL,
        key TEXT NOT NULL,
        PRIMARY KEY (repo, kind, key)
    )",
    ),
    (
        "index",
        "sqlite_autoindex_module_variable_state_1",
        "module_variable_state",
        "",
    ),
    (
        "table",
        "role_rights",
        "role_rights",
        "CREATE TABLE role_rights (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        repo TEXT NOT NULL,
        role_name TEXT NOT NULL,
        object_name TEXT NOT NULL,
        right_name TEXT NOT NULL,
        -- object_name_key = lower(object_name): регистронезависимый поиск прав
        -- по объекту (кириллица — в Rust), используется find_references.role_rights.
        object_name_key TEXT NOT NULL DEFAULT '',
        UNIQUE(repo, role_name, object_name, right_name)
    )",
    ),
    ("index", "sqlite_autoindex_role_rights_1", "role_rights", ""),
    (
        "index",
        "idx_rr_object",
        "role_rights",
        "CREATE INDEX idx_rr_object ON role_rights(repo, object_name)",
    ),
    (
        "index",
        "idx_rr_object_key",
        "role_rights",
        "CREATE INDEX idx_rr_object_key ON role_rights(repo, object_name_key)",
    ),
    (
        "index",
        "idx_rr_role",
        "role_rights",
        "CREATE INDEX idx_rr_role ON role_rights(repo, role_name)",
    ),
    (
        "table",
        "role_rights_flags",
        "role_rights_flags",
        "CREATE TABLE role_rights_flags (
        repo TEXT NOT NULL,
        role_name TEXT NOT NULL,
        set_for_new_objects INTEGER NOT NULL,
        set_for_attributes_by_default INTEGER NOT NULL,
        independent_rights_of_child_objects INTEGER NOT NULL,
        PRIMARY KEY (repo, role_name)
    )",
    ),
    (
        "index",
        "sqlite_autoindex_role_rights_flags_1",
        "role_rights_flags",
        "",
    ),
    (
        "table",
        "role_rights_details",
        "role_rights_details",
        "CREATE TABLE role_rights_details (
        repo TEXT NOT NULL,
        role_name TEXT NOT NULL,
        object_name TEXT NOT NULL,
        object_name_key TEXT NOT NULL,
        right_name TEXT NOT NULL,
        granted INTEGER NOT NULL,
        PRIMARY KEY (repo, role_name, object_name, right_name, granted)
    )",
    ),
    (
        "index",
        "sqlite_autoindex_role_rights_details_1",
        "role_rights_details",
        "",
    ),
    (
        "index",
        "idx_rrd_object",
        "role_rights_details",
        "CREATE INDEX idx_rrd_object ON role_rights_details(repo, object_name_key)",
    ),
    (
        "table",
        "metadata_parse_issues",
        "metadata_parse_issues",
        "CREATE TABLE metadata_parse_issues (
        repo TEXT NOT NULL,
        path TEXT NOT NULL,
        layer TEXT NOT NULL,
        owner TEXT NOT NULL,
        message TEXT NOT NULL,
        PRIMARY KEY (repo, path, layer)
    )",
    ),
    (
        "index",
        "sqlite_autoindex_metadata_parse_issues_1",
        "metadata_parse_issues",
        "",
    ),
    (
        "index",
        "idx_mpi_owner",
        "metadata_parse_issues",
        "CREATE INDEX idx_mpi_owner ON metadata_parse_issues(repo, layer, owner)",
    ),
    (
        "table",
        "metadata_code_usages",
        "metadata_code_usages",
        "CREATE TABLE metadata_code_usages (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        repo TEXT NOT NULL,
        object_ref TEXT NOT NULL,
        object_ref_key TEXT NOT NULL,
        member_path TEXT,
        usage_kind TEXT NOT NULL,
        file_path TEXT NOT NULL,
        line INTEGER NOT NULL
    )",
    ),
    (
        "index",
        "idx_mcu_ref",
        "metadata_code_usages",
        "CREATE INDEX idx_mcu_ref ON metadata_code_usages(repo, object_ref_key)",
    ),
    (
        "index",
        "idx_mcu_file",
        "metadata_code_usages",
        "CREATE INDEX idx_mcu_file ON metadata_code_usages(repo, file_path)",
    ),
    (
        "table",
        "dcs_schemas",
        "dcs_schemas",
        "CREATE TABLE dcs_schemas (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        repo TEXT NOT NULL,
        template_full_name TEXT NOT NULL,
        owner_full_name TEXT NOT NULL,
        title TEXT,
        content_file TEXT,
        data_sets_json TEXT,
        links_json TEXT,
        calculated_fields_json TEXT,
        totals_json TEXT,
        parameters_json TEXT,
        variants_json TEXT,
        templates_count INTEGER NOT NULL DEFAULT 0,
        data_sets_count INTEGER NOT NULL DEFAULT 0,
        fields_count INTEGER NOT NULL DEFAULT 0,
        links_count INTEGER NOT NULL DEFAULT 0,
        calculated_fields_count INTEGER NOT NULL DEFAULT 0,
        totals_count INTEGER NOT NULL DEFAULT 0,
        parameters_count INTEGER NOT NULL DEFAULT 0,
        variants_count INTEGER NOT NULL DEFAULT 0,
        nested_schemas_json TEXT,
        UNIQUE(repo, template_full_name)
    )",
    ),
    ("index", "sqlite_autoindex_dcs_schemas_1", "dcs_schemas", ""),
    (
        "index",
        "idx_dcs_owner",
        "dcs_schemas",
        "CREATE INDEX idx_dcs_owner ON dcs_schemas(repo, owner_full_name)",
    ),
    (
        "table",
        "dcs_datasets",
        "dcs_datasets",
        "CREATE TABLE dcs_datasets (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        repo TEXT NOT NULL,
        template_full_name TEXT NOT NULL,
        data_set_name TEXT NOT NULL,
        kind TEXT NOT NULL DEFAULT 'query',
        data_source TEXT,
        object_name TEXT,
        query_text TEXT,
        fields_json TEXT,
         parent_set TEXT NOT NULL DEFAULT '',
         parent_id INTEGER,
         nested_schema TEXT NOT NULL DEFAULT ''
    )",
    ),
    (
        "index",
        "idx_dcs_ds_template",
        "dcs_datasets",
        "CREATE INDEX idx_dcs_ds_template ON dcs_datasets(repo, template_full_name)",
    ),
    (
        "index",
        "idx_files_path",
        "files",
        "CREATE INDEX idx_files_path         ON files(path)",
    ),
    (
        "index",
        "idx_files_hash",
        "files",
        "CREATE INDEX idx_files_hash         ON files(content_hash)",
    ),
    (
        "index",
        "idx_functions_name",
        "functions",
        "CREATE INDEX idx_functions_name     ON functions(name)",
    ),
    (
        "index",
        "idx_functions_name_nfc",
        "functions",
        "CREATE INDEX idx_functions_name_nfc ON functions(unicode_nfc(name))",
    ),
    (
        "index",
        "idx_functions_qname",
        "functions",
        "CREATE INDEX idx_functions_qname    ON functions(qualified_name)",
    ),
    (
        "index",
        "idx_functions_file",
        "functions",
        "CREATE INDEX idx_functions_file     ON functions(file_id)",
    ),
    (
        "index",
        "idx_classes_name",
        "classes",
        "CREATE INDEX idx_classes_name       ON classes(name)",
    ),
    (
        "index",
        "idx_classes_file",
        "classes",
        "CREATE INDEX idx_classes_file       ON classes(file_id)",
    ),
    (
        "index",
        "idx_imports_module",
        "imports",
        "CREATE INDEX idx_imports_module     ON imports(module)",
    ),
    (
        "index",
        "idx_imports_name",
        "imports",
        "CREATE INDEX idx_imports_name       ON imports(name)",
    ),
    (
        "index",
        "idx_imports_file",
        "imports",
        "CREATE INDEX idx_imports_file       ON imports(file_id)",
    ),
    (
        "index",
        "idx_calls_caller",
        "calls",
        "CREATE INDEX idx_calls_caller       ON calls(caller)",
    ),
    (
        "index",
        "idx_calls_callee",
        "calls",
        "CREATE INDEX idx_calls_callee       ON calls(callee)",
    ),
    (
        "index",
        "idx_calls_file",
        "calls",
        "CREATE INDEX idx_calls_file         ON calls(file_id)",
    ),
    (
        "index",
        "idx_variables_name",
        "variables",
        "CREATE INDEX idx_variables_name     ON variables(name)",
    ),
    (
        "index",
        "idx_variables_file",
        "variables",
        "CREATE INDEX idx_variables_file     ON variables(file_id)",
    ),
    (
        "trigger",
        "fts_functions_insert",
        "functions",
        "CREATE TRIGGER fts_functions_insert
AFTER INSERT ON functions BEGIN
    INSERT INTO fts_functions(rowid, name, qualified_name, docstring, body)
    VALUES (new.id, new.name, new.qualified_name, new.docstring, new.body);
END",
    ),
    (
        "trigger",
        "fts_functions_delete",
        "functions",
        "CREATE TRIGGER fts_functions_delete
AFTER DELETE ON functions BEGIN
    INSERT INTO fts_functions(fts_functions, rowid, name, qualified_name, docstring, body)
    VALUES ('delete', old.id, old.name, old.qualified_name, old.docstring, old.body);
END",
    ),
    (
        "trigger",
        "fts_functions_update",
        "functions",
        "CREATE TRIGGER fts_functions_update
AFTER UPDATE ON functions BEGIN
    INSERT INTO fts_functions(fts_functions, rowid, name, qualified_name, docstring, body)
    VALUES ('delete', old.id, old.name, old.qualified_name, old.docstring, old.body);
    INSERT INTO fts_functions(rowid, name, qualified_name, docstring, body)
    VALUES (new.id, new.name, new.qualified_name, new.docstring, new.body);
END",
    ),
    (
        "trigger",
        "fts_classes_insert",
        "classes",
        "CREATE TRIGGER fts_classes_insert
AFTER INSERT ON classes BEGIN
    INSERT INTO fts_classes(rowid, name, docstring, body)
    VALUES (new.id, new.name, new.docstring, new.body);
END",
    ),
    (
        "trigger",
        "fts_classes_delete",
        "classes",
        "CREATE TRIGGER fts_classes_delete
AFTER DELETE ON classes BEGIN
    INSERT INTO fts_classes(fts_classes, rowid, name, docstring, body)
    VALUES ('delete', old.id, old.name, old.docstring, old.body);
END",
    ),
    (
        "trigger",
        "fts_classes_update",
        "classes",
        "CREATE TRIGGER fts_classes_update
AFTER UPDATE ON classes BEGIN
    INSERT INTO fts_classes(fts_classes, rowid, name, docstring, body)
    VALUES ('delete', old.id, old.name, old.docstring, old.body);
    INSERT INTO fts_classes(rowid, name, docstring, body)
    VALUES (new.id, new.name, new.docstring, new.body);
END",
    ),
    (
        "trigger",
        "pe_fts_insert",
        "procedure_enrichment",
        "CREATE TRIGGER pe_fts_insert
    AFTER INSERT ON procedure_enrichment BEGIN
        INSERT INTO fts_procedure_enrichment(rowid, terms)
        VALUES (new.id, new.terms);
    END",
    ),
    (
        "trigger",
        "pe_fts_delete",
        "procedure_enrichment",
        "CREATE TRIGGER pe_fts_delete
    AFTER DELETE ON procedure_enrichment BEGIN
        INSERT INTO fts_procedure_enrichment(fts_procedure_enrichment, rowid, terms)
        VALUES ('delete', old.id, old.terms);
    END",
    ),
    (
        "trigger",
        "pe_fts_update",
        "procedure_enrichment",
        "CREATE TRIGGER pe_fts_update
    AFTER UPDATE ON procedure_enrichment BEGIN
        INSERT INTO fts_procedure_enrichment(fts_procedure_enrichment, rowid, terms)
        VALUES ('delete', old.id, old.terms);
        INSERT INTO fts_procedure_enrichment(rowid, terms)
        VALUES (new.id, new.terms);
    END",
    ),
    (
        "index",
        "idx_pcg_caller",
        "proc_call_graph",
        "CREATE INDEX idx_pcg_caller ON proc_call_graph(repo, caller_proc_key)",
    ),
    (
        "index",
        "idx_pcg_call_type_nd",
        "proc_call_graph",
        "CREATE INDEX idx_pcg_call_type_nd ON proc_call_graph(repo, call_type) WHERE call_type <> 'direct'",
    ),
    (
        "index",
        "idx_pcg_callee_key",
        "proc_call_graph",
        "CREATE INDEX idx_pcg_callee_key ON proc_call_graph(repo, callee_proc_key) WHERE callee_proc_key IS NOT NULL",
    ),
    (
        "index",
        "idx_def_source",
        "direct_edge_files",
        "CREATE INDEX idx_def_source ON direct_edge_files(repo, source_file)",
    ),
    (
        "table",
        "sqlite_stat1",
        "sqlite_stat1",
        "CREATE TABLE sqlite_stat1(tbl,idx,stat)",
    ),
    (
        "table",
        "sqlite_stat4",
        "sqlite_stat4",
        "CREATE TABLE sqlite_stat4(tbl,idx,neq,nlt,ndlt,sample)",
    ),
];
