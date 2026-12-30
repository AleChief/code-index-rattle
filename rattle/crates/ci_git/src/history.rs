//! `git_log`: история ревизии, по желанию только с правками в одном пути.

use ci_json::Json;
use ci_tools::page::PageInfo;

use crate::answer::{Fields, finish, number, pin, put};
use crate::args::Args;
use crate::failure::GitError;
use crate::follow::History;
use crate::patch::abbrev_length;
use crate::pathspec::Pathspec;
use crate::place::Place;

pub fn git_log(place: &mut Place, args: &Args) -> Result<String, GitError> {
    let limit = place.positive(args.count("limit"), 20, "limit")?;
    let path = args.text("path");
    if let Some(path) = path {
        place.check_path(path)?;
    }
    let offset = args.count("offset").unwrap_or(0);
    let rev = place.resolve(
        args.text("rev").unwrap_or("HEAD"),
        None,
        true,
        args.text("tz"),
    )?;
    let mut paths = Vec::new();
    if let Some(path) = path {
        paths.push(path.to_string());
    }
    let repo = &place.repo;
    let spec = Pathspec::parse(
        &paths,
        &repo.prefix,
        repo.work_tree.as_deref(),
        &repo.git_dir,
    );
    let spec = match spec {
        Ok(spec) => spec,
        Err(stderr) => return Err(place.failed(stderr.as_str())),
    };
    let mut walk = match History::new(&mut place.repo, &rev.hash, &spec) {
        Ok(walk) => walk,
        Err(stderr) => return Err(place.failed(stderr.as_str())),
    };
    let abbrev = abbrev_length(&place.repo);
    let mut commits = Vec::new();
    let mut total = 0;
    loop {
        let oid = match walk.next(&mut place.repo) {
            Ok(Some(oid)) => oid,
            Ok(None) => break,
            Err(stderr) => return Err(place.failed(stderr.as_str())),
        };
        total += 1;
        if total <= offset || commits.len() >= limit {
            continue;
        }
        let details = place.details(&oid)?;
        // Разделитель полей может встретиться и внутри них: тогда граница сдвигается,
        // как у оригинала, который режет готовую строку.
        let mut rest = String::from_utf8_lossy(&details.author).into_owned();
        rest.push('\u{1f}');
        rest.push_str(&String::from_utf8_lossy(&details.subject));
        let (author, subject) = rest.split_once('\u{1f}').unwrap_or(("", ""));
        let mut commit: Fields = Vec::new();
        put(&mut commit, "hash", Json::String(oid.to_hex()));
        put(
            &mut commit,
            "short",
            Json::String(place.repo.odb.abbreviate(&oid, abbrev)),
        );
        put(&mut commit, "date", Json::String(details.date));
        put(&mut commit, "author", Json::text(author));
        put(&mut commit, "subject", Json::text(subject));
        commits.push(Json::Object(commit));
    }
    let shown = commits.len();
    let mut out: Fields = Vec::new();
    put(&mut out, "repo", Json::text(place.alias.as_str()));
    put(&mut out, "rev", rev.to_json());
    put(&mut out, "commits", Json::Array(commits));
    put(&mut out, "shown", number(shown));
    put(&mut out, "total", number(total));
    put(&mut out, "limit", number(limit));
    let page = PageInfo::of_total(offset, shown, total);
    put(&mut out, "truncated", Json::Bool(page.has_more));
    page.put_pinned(&mut out, pin(&[("rev", &rev)]));
    if page.has_more {
        let hint = "история обрезана по limit: увеличьте limit или сузьте path/rev";
        put(&mut out, "hint", Json::text(hint));
    }
    // Удалённый файл историю сохраняет, поэтому пусто бывает только без пути вовсе.
    if let Some(path) = path.filter(|_| total == 0) {
        let hint = format!(
            "в истории '{}' пути '{path}' не было: проверьте его через list_files",
            rev.input
        );
        put(&mut out, "hint", Json::String(hint));
    }
    Ok(finish(out))
}
