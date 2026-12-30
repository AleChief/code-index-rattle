//! Тесты `daemon_core/config.rs` оригинала.

use ci_config::DaemonConfig;
use ci_config::daemon::{
    BULK_BATCH_THRESHOLD, IndexerSection, MAX_CODE_FILE_SIZE, PathEntry, parse,
};

fn read(text: &str) -> DaemonConfig {
    parse(text).unwrap()
}

#[test]
fn an_empty_file_gives_the_defaults() {
    let config = read("");
    assert_eq!(config, DaemonConfig::default());
    assert!(config.enrichment.is_none());
    assert!(config.paths.is_empty());
    assert!(config.cache_targets.is_empty());
    assert!(config.tools.is_empty());
    assert_eq!(config.daemon.http_host, "127.0.0.1");
    assert_eq!(config.daemon.http_port, 0);
    assert_eq!(config.daemon.log_level, "info");
    assert_eq!(config.daemon.max_concurrent_initial, 1);
    assert!(!config.daemon.check_for_updates);
    assert_eq!(config.daemon.update_check_interval_minutes, 360);
    assert_eq!(config.indexer, IndexerSection::default());
    assert!(config.mcp.mass_mode_tools.is_empty());
    assert!(config.mcp.dedup_enabled);
    assert!(config.mcp.default_repo.is_none());
    assert_eq!(config.mcp.tool_timeout_sec, 120);
    assert_eq!(config.mcp.batch_wait_ms, 5000);
    assert_eq!(config.mcp.sessions.idle_sec, 3600);
    assert_eq!(config.mcp.sessions.retention_sec, 604_800);
    assert_eq!(config.mcp.sessions.max_saved, 1000);
    assert_eq!(config.mcp.sessions.cleanup_sec, 900);
    assert!(config.cap.max_response_bytes.is_none());
    assert!(config.cap.max_function_body_chars.is_none());
    assert!(config.cap.cap_tools.is_empty());
    assert!(config.cap.cap_enabled.is_none());
}

#[test]
fn update_check_settings_are_read() {
    let config = read("[daemon]\ncheck_for_updates = true\nupdate_check_interval_minutes = 30\n");
    assert!(config.daemon.check_for_updates);
    assert_eq!(config.daemon.update_check_interval_minutes, 30);
    for value in ["0", "-5", "1.5", "\"60\""] {
        let text = format!(
            "[daemon]\ncheck_for_updates = true\nupdate_check_interval_minutes = {value}\n"
        );
        assert!(parse(text.as_str()).is_err(), "{value}");
    }
}

#[test]
fn paths_are_read() {
    let config = read(
        "[daemon]\nhttp_port = 61782\n\n[[paths]]\npath = \"/tmp/a\"\n\n[[paths]]\npath = \"/tmp/b\"\ndebounce_ms = 2500\nquick_window_ms = 0\nmax_code_file_size_bytes = 2097152\n",
    );
    assert_eq!(config.daemon.http_port, 61782);
    assert_eq!(config.paths.len(), 2);
    let plain = PathEntry {
        path: "/tmp/a".to_string(),
        ..PathEntry::default()
    };
    assert_eq!(config.paths[0], plain);
    let expected = PathEntry {
        path: "/tmp/b".to_string(),
        debounce_ms: Some(2500),
        quick_window_ms: Some(0),
        max_code_file_size_bytes: Some(2_097_152),
        ..PathEntry::default()
    };
    assert_eq!(config.paths[1], expected);
}

#[test]
fn the_alias_defaults_to_the_folder_name() {
    let config = read(
        "[[paths]]\npath = \"C:/Выгрузка обработок\"\nalias = \"widgets\"\n[[paths]]\npath = \"C:/Repo1C\"\n[[paths]]\npath = \"C:/Some Folder Name\"\n[[paths]]\npath = \"/\"\n",
    );
    let mut aliases = Vec::new();
    for entry in &config.paths {
        aliases.push(entry.effective_alias());
    }
    assert_eq!(
        aliases,
        ["widgets", "repo1c", "some_folder_name", "default"]
    );
    assert_eq!(config.paths[1].alias, None);
}

#[test]
fn the_language_is_optional() {
    let config = read(
        "[[paths]]\npath = \"/srv/repos/ut\"\nlanguage = \"bsl\"\n[[paths]]\npath = \"/srv/repos/myproject\"\n",
    );
    assert_eq!(config.paths[0].language.as_deref(), Some("bsl"));
    assert!(config.paths[1].language.is_none());
}

#[test]
fn enrichment_is_read() {
    let config = read(
        "[enrichment]\nenabled = true\nurl = \"https://openrouter.ai/api/v1/chat/completions\"\nmodel = \"anthropic/claude-haiku-4.5\"\napi_key_env = \"OPENROUTER_API_KEY\"\n",
    );
    let enrichment = config.enrichment.unwrap();
    assert!(enrichment.enabled);
    assert_eq!(enrichment.provider, "openai_compatible");
    assert_eq!(enrichment.batch_size, 20);
    assert!(!enrichment.prompt_template.is_empty());
    assert_eq!(
        enrichment.url,
        "https://openrouter.ai/api/v1/chat/completions"
    );
    assert_eq!(
        enrichment.api_key_env.as_deref(),
        Some("OPENROUTER_API_KEY")
    );
    assert_eq!(
        enrichment.signature(),
        "openai_compatible:anthropic/claude-haiku-4.5"
    );

    let config = read(
        "[enrichment]\nenabled = false\nurl = \"http://127.0.0.1:11434/v1/chat/completions\"\nmodel = \"qwen2.5:7b\"\n",
    );
    let enrichment = config.enrichment.unwrap();
    assert!(!enrichment.enabled);
    assert_eq!(enrichment.signature(), "openai_compatible:qwen2.5:7b");
}

#[test]
fn a_path_limit_wins_over_the_common_one() {
    let config = read(
        "[indexer]\nbulk_batch_threshold = 5000\nmax_code_file_size_bytes = 2048\n[[paths]]\npath = \"/tmp/a\"\n[[paths]]\npath = \"/tmp/b\"\nbulk_batch_threshold = 3000\nmax_code_file_size_bytes = 1024\n",
    );
    let empty = IndexerSection::default();
    assert_eq!(config.paths[0].bulk_batch_threshold(&config.indexer), 5000);
    assert_eq!(config.paths[1].bulk_batch_threshold(&config.indexer), 3000);
    assert_eq!(
        config.paths[0].bulk_batch_threshold(&empty),
        BULK_BATCH_THRESHOLD
    );
    assert_eq!(BULK_BATCH_THRESHOLD, 8000);
    assert_eq!(config.paths[0].max_code_file_size(&config.indexer), 2048);
    assert_eq!(config.paths[1].max_code_file_size(&config.indexer), 1024);
    assert_eq!(
        config.paths[0].max_code_file_size(&empty),
        MAX_CODE_FILE_SIZE
    );
    assert_eq!(MAX_CODE_FILE_SIZE, 5 * 1024 * 1024);
}

#[test]
fn cache_targets_and_tools_are_read() {
    let config = read(
        "[tools]\nenabled = [\"read_file\", \"grep_code\"]\n[[cache_targets]]\nurl = \"http://127.0.0.1:8011\"\n[[cache_targets]]\nurl = \"http://192.0.2.5:8011\"\n",
    );
    assert_eq!(
        config.cache_targets,
        ["http://127.0.0.1:8011", "http://192.0.2.5:8011"]
    );
    assert_eq!(config.tools, ["read_file", "grep_code"]);
    assert!(read("[tools]\nenabled = []\n").tools.is_empty());
}

#[test]
fn mcp_settings_do_not_depend_on_each_other() {
    let config = read("[mcp]\ndedup_enabled = false\n");
    assert!(!config.mcp.dedup_enabled);
    assert!(config.mcp.mass_mode_tools.is_empty());
    let config = read("[mcp]\ndefault_repo = \"x\"\ntool_timeout_sec = 0\nbatch_wait_ms = 0\n");
    assert_eq!(config.mcp.default_repo.as_deref(), Some("x"));
    assert_eq!(config.mcp.tool_timeout_sec, 0);
    assert_eq!(config.mcp.batch_wait_ms, 0);
    let config = read("[mcp]\nmass_mode_tools = [\"get_object_structure\"]\n");
    assert_eq!(config.mcp.mass_mode_tools, ["get_object_structure"]);
    let config = read("[mcp.sessions]\nidle_sec = 10\nmax_saved = 5\n");
    assert_eq!(config.mcp.sessions.idle_sec, 10);
    assert_eq!(config.mcp.sessions.max_saved, 5);
    assert_eq!(config.mcp.sessions.cleanup_sec, 900);
}

#[test]
fn cap_settings_are_read() {
    let config = read(
        "[cap]\nmax_response_bytes = 32000\nmax_function_body_chars = 9000\ncap_tools = [\"get_event_subscriptions\", \"bsl_sql\"]\ncap_enabled = false\n",
    );
    assert_eq!(config.cap.max_response_bytes, Some(32000));
    assert_eq!(config.cap.max_function_body_chars, Some(9000));
    assert_eq!(config.cap.cap_tools, ["get_event_subscriptions", "bsl_sql"]);
    assert_eq!(config.cap.cap_enabled, Some(false));
    assert!(config.mcp.mass_mode_tools.is_empty());
}

#[test]
fn git_settings_are_read_as_written() {
    let config = read("[[paths]]\npath = '/srv/export'\n");
    assert_eq!(
        (config.paths[0].git, &config.paths[0].git_path),
        (None, &None)
    );
    let config =
        read("[[paths]]\npath = '/srv/export/base'\ngit = true\ngit_path = '/srv/export'\n");
    assert_eq!(config.paths[0].git, Some(true));
    assert_eq!(config.paths[0].git_path.as_deref(), Some("/srv/export"));
    let config = read("[[paths]]\npath = '/srv/export/base'\ngit_path = '/srv/export'\n");
    assert_eq!(config.paths[0].git, None);
    assert_eq!(config.paths[0].git_path.as_deref(), Some("/srv/export"));
}
