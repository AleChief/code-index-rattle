//! Фоновые дела сервера: слежение за файлами настроек и уборка сессий.

use crate::http::Site;
use crate::protocol;
use crate::settings;
use crate::stdio::Output;
use crate::tools::Tools;
use ci_daemon::changes;
use ci_daemon::log;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Шаг слежения. Правка применяется, когда файл не менялся весь шаг: редактор пишет его
/// в несколько приёмов.
const TICK: Duration = Duration::from_millis(500);
/// Через сколько свободная память отдаётся системе, если вызовы идут без остановки.
const RELEASE_TIME: Duration = Duration::from_secs(60);

/// Клиенты, которым сообщается о новом перечне инструментов.
pub enum Clients {
    Http(Arc<Site>),
    Stdio(Arc<Output>),
}

impl Clients {
    fn notify(&self, text: &str) {
        match self {
            Clients::Http(site) => site.notify(text),
            Clients::Stdio(output) => output.notify(text.to_string()),
        }
    }
}

pub struct Chores {
    pub tools: Arc<Tools>,
    pub clients: Clients,
    /// Файл из `--config`, а в федеративном режиме — `serve.toml` и `daemon.toml`.
    pub config_files: Vec<String>,
    pub is_stopping: AtomicBool,
}

impl Chores {
    /// Работает, пока сервер не остановлен.
    pub fn run(&self) {
        let mut seen = self.stamps();
        let mut applied = seen.clone();
        if !self.config_files.is_empty() {
            log::info(format!(
                "config_watch: отслеживаю изменения {} (задержка {} мс)",
                self.config_files.join(", "),
                TICK.as_millis()
            ));
        }
        let cleanup = Duration::from_secs(u64::from(self.tools.settings.sessions.cleanup_sec));
        let mut cleaned = Instant::now();
        let (mut steps, mut held) = (0, 0);
        let mut is_dirty = false;
        let mut released = Instant::now();
        while !self.is_stopping.load(Ordering::Relaxed) {
            std::thread::sleep(TICK);
            let now = self.stamps();
            if self.is_whole(&now, &seen, &applied) && now == seen && now != applied {
                applied = now.clone();
                self.reload();
            }
            seen = now;
            // Запрос по всему индексу и забытые ответы сессий оставляют распределителю сотни
            // мегабайт. Отдавать их после каждого вызова дорого, а в тишине незаметно.
            let (now, kept) = (self.tools.steps(), self.forget_replies());
            let is_quiet = now == steps;
            is_dirty = is_dirty || !is_quiet || kept < held;
            if is_dirty && (is_quiet || released.elapsed() >= RELEASE_TIME) {
                ci_memory::release();
                released = Instant::now();
                is_dirty = false;
            }
            (steps, held) = (now, kept);
            if cleaned.elapsed() >= cleanup {
                cleaned = Instant::now();
                if let Clients::Http(site) = &self.clients {
                    site.clean();
                }
            }
        }
    }

    fn forget_replies(&self) -> usize {
        match &self.clients {
            Clients::Http(site) => site.forget_replies(),
            Clients::Stdio(_) => 0,
        }
    }

    fn stamps(&self) -> Vec<Option<changes::Stamp>> {
        let mut out = Vec::new();
        for file in &self.config_files {
            out.push(changes::stamp(file.as_str()));
        }
        out
    }

    /// Все ли прежние файлы на месте: редактор может заменять файл удалением.
    fn is_whole(
        &self,
        now: &[Option<changes::Stamp>],
        seen: &[Option<changes::Stamp>],
        applied: &[Option<changes::Stamp>],
    ) -> bool {
        let mut is_whole = true;
        for (at, file) in self.config_files.iter().enumerate() {
            if now[at].is_some() || applied[at].is_none() {
                continue;
            }
            is_whole = false;
            if seen[at].is_some() {
                log::warn(format!(
                    "config_watch: {file} временно отсутствует, действуют прежние настройки"
                ));
            }
        }
        is_whole
    }

    fn reload(&self) {
        if let Clients::Http(site) = &self.clients {
            if site.reload().is_some() {
                return;
            }
        }
        let Some(file) = self.config_files.first() else {
            return;
        };
        let places = match settings::reload(file.as_str()) {
            Ok(places) => places,
            Err(error) => {
                log::warn(format!(
                    "config_watch: не удалось применить изменения {file}: {error}"
                ));
                return;
            }
        };
        let is_changed = self.tools.apply(places.as_slice());
        log::info(format!("config_watch: перечитан {file}"));
        if is_changed {
            log::info("Перечень инструментов изменился, отправляю tools/list_changed.".to_string());
            self.clients.notify(protocol::tools_changed().as_str());
        }
    }
}
