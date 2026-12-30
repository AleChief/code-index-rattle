//! Конфигурация демона и сервера копии.

use crate::paths;
use ci_json::Json;

const TITLE: &str = "# Конфигурация копии проекта\n";
const HOST: &str = "127.0.0.1";

fn field(name: &str, value: Json) -> (String, Json) {
    (name.to_string(), value)
}

pub struct Settings<'a> {
    pub port: u16,
    pub alias: &'a str,
    pub language: Option<&'a str>,
}

/// Пишет `daemon.toml` и `serve.toml` в каталог `home`.
pub fn write(home: &str, dest: &str, settings: &Settings<'_>) -> Result<(), String> {
    if let Err(error) = std::fs::create_dir_all(home) {
        return Err(format!("{home}: {error}"));
    }
    let path = paths::absolute(dest)?.replace('\\', "/");
    let port = i64::from(settings.port);
    let mut place = vec![
        field("path", Json::text(path.as_str())),
        field("alias", Json::text(settings.alias)),
    ];
    if let Some(language) = settings.language {
        place.push(field("language", Json::text(language)));
    }
    let url = format!("http://{HOST}:{port}");
    let daemon = Json::Object(vec![
        // Порт демон выбирает сам и пишет в `daemon.json`.
        field(
            "daemon",
            Json::Object(vec![field("http_port", Json::Int(0))]),
        ),
        field(
            "cache_targets",
            Json::Array(vec![Json::Object(vec![field(
                "url",
                Json::text(url.as_str()),
            )])]),
        ),
        field("paths", Json::Array(vec![Json::Object(place)])),
    ]);
    let serve = Json::Object(vec![
        field("me", Json::Object(vec![field("ip", Json::text(HOST))])),
        field(
            "paths",
            Json::Array(vec![Json::Object(vec![
                field("alias", Json::text(settings.alias)),
                field("ip", Json::text(HOST)),
                field("port", Json::Int(port)),
            ])]),
        ),
    ]);
    for (name, config) in [("daemon.toml", daemon), ("serve.toml", serve)] {
        let text = format!("{TITLE}{}", ci_toml::to_text(&config)?);
        let file = paths::join(home, name);
        if let Err(error) = std::fs::write(file.as_str(), text) {
            return Err(format!("{file}: {error}"));
        }
    }
    Ok(())
}
