//! Поиск по набору репозиториев, в том числе на разных машинах.

use crate::answers;
use crate::fields::field;
use crate::peers::Peers;
use crate::repos::{Repo, Step};
use crate::rpc::RpcError;
use crate::settings::Peer;
use crate::tools::{Call, Entry, Tools, plain};
use ci_json::Json;
use ci_tools::multi::Search;
use ci_tools::remote::{self, Forwarded};
use ci_tools::{Limits, Reply, Source};
use std::time::Duration;

/// Предел поиска по набору.
const SET_TIME: Duration = Duration::from_secs(30);
/// Запас до предела одного вызова: другая машина, которая не отвечает, не должна отнять
/// у клиента находки остальных.
const RESERVE: Duration = Duration::from_millis(300);

/// Ищет в репозиториях `aliases` по очереди. Папка, которая не готова, отвечает своим
/// состоянием, остальные — находками.
pub fn search(tools: &Tools, call: &Call, aliases: &[String]) -> Result<Reply, RpcError> {
    let name = call.name.as_str();
    let time = match tools.tool_time() {
        Some(limit) => SET_TIME.min(limit.saturating_sub(RESERVE)),
        None => SET_TIME,
    };
    let limits = if tools.is_patient() {
        call.limits.clone()
    } else {
        call.limits.until(call.started.checked_add(time))
    };
    // Отказ набору у оригинала — ошибка протокола, а не ответ инструмента.
    let mut search = match Search::new(name, &call.arguments, &limits) {
        Ok(search) => search,
        Err(message) => return Err(RpcError::invalid_params(message)),
    };
    for alias in aliases {
        let left = time.saturating_sub(call.started.elapsed());
        if left.is_zero() && !tools.is_patient() {
            search.skip(alias.as_str(), "timeout");
            continue;
        }
        let Some(args) = search.next(alias.as_str()) else {
            continue;
        };
        match tools.find(alias.as_str()) {
            Some(Entry::Here(repo)) => here(tools, call, &mut search, &repo, &args),
            Some(Entry::There(peer)) => {
                there(tools.peers(), name, &mut search, &peer, args, left);
            }
            None => search.miss(alias.as_str()),
        }
    }
    match search.finish() {
        Ok(value) => Ok(plain(&value)),
        Err(message) => Err(RpcError::invalid_params(message)),
    }
}

fn here(tools: &Tools, call: &Call, search: &mut Search, repo: &Repo, args: &Json) {
    let alias = repo.alias.as_str();
    let is_object = call.name.as_str() == "get_object_structure";
    if is_object && let Some(answer) = answers::other_language(repo, call.name.as_str()) {
        search.add(alias, answer);
        return;
    }
    let step = if is_object { Step::Full } else { Step::Text };
    let snapshot = match tools.ask(repo, step, call.started) {
        Ok(snapshot) => snapshot,
        Err(answer) => {
            search.add(alias, answer);
            return;
        }
    };
    if is_object {
        search.add(alias, object_of(&call.limits, alias, &snapshot, args));
        return;
    }
    let bound = snapshot.extra.bindings(alias, &snapshot.index);
    let live = repo.live();
    let source = Source {
        alias,
        index: &snapshot.index,
        bindings: bound.get(),
        language: live.language.as_deref(),
    };
    search.here(&source, args);
}

fn there(peers: &Peers, name: &str, search: &mut Search, peer: &Peer, args: Json, left: Duration) {
    let alias = peer.alias.as_str();
    let forwarded = if name == "get_object_structure" {
        Forwarded::plain(args)
    } else {
        match remote::forward(name, &args) {
            Ok(forwarded) => forwarded,
            Err(reply) => {
                search.add(alias, value_of(reply.text));
                return;
            }
        }
    };
    let time = asked_time(left);
    let request = search.request(forwarded.args.clone(), time);
    match peers.search(peer, &request) {
        Ok(response) => search.there(alias, &forwarded, response),
        Err(trouble) => {
            if trouble.is_count_lost {
                search.lose_count();
            }
            search.add(alias, trouble.payload);
        }
    }
}

/// Сколько времени просить у другой машины, мс. Секунда с запасом остаётся на проверку
/// узла, если он не ответит.
fn asked_time(left: Duration) -> u64 {
    const CHECK: u64 = 1_200;
    let left = u64::try_from(left.as_millis())
        .unwrap_or(u64::MAX)
        .min(remote::MAX_TIME_MS);
    if left > 3_000 {
        left - CHECK
    } else {
        left.max(1)
    }
}

/// Ответ `get_object_structure` одного репозитория. Служебное `_meta` снимают
/// `Search::add` и `Response::of`: первому нужен его размер.
pub fn object_of(
    limits: &Limits,
    alias: &str,
    snapshot: &crate::repos::Snapshot,
    args: &Json,
) -> Json {
    let name = "get_object_structure";
    match snapshot
        .extra
        .call(alias, &snapshot.index, name, args, limits)
    {
        Some(reply) => value_of(reply.text),
        None => refused(format!(
            "инструмент {name} есть только у репозиториев 1С, а '{alias}' — другой"
        )),
    }
}

fn refused(message: String) -> Json {
    Json::Object(vec![field("error", Json::String(message))])
}

fn value_of(text: String) -> Json {
    match Json::parse(text.as_str()) {
        Ok(value) => value,
        Err(_) => refused(text),
    }
}
