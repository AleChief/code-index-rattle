//! Показывает по частям, что читает `ci_git`: объекты, ревизии, историю, сравнения и
//! ответы инструментов. Ответы сверяют `history.py`, `revisions.py`, `tools.py` и `damage.py`.

use ci_base::index::Index;
use ci_bsl_tools::BslRepo;
use ci_git::GitRepo;
use ci_git::follow::History;
use ci_git::odb::ReadError;
use ci_git::oid::Oid;
use ci_git::patch::{Differ, Renames, abbrev_length};
use ci_git::pathspec::Pathspec;
use ci_git::repo::Repo;
use ci_git::revparse::{Want, resolve, tree_of, verify};
use ci_json::Json;
use ci_tools::Limits;
use ci_tools::bindings::NoBindings;
use std::collections::BTreeMap;
use std::io::{BufRead, Read, Write};

const LANGUAGES: [&str; 14] = [
    "python",
    "javascript",
    "typescript",
    "java",
    "rust",
    "go",
    "bsl",
    "php",
    "c",
    "cpp",
    "csharp",
    "ruby",
    "swift",
    "html",
];

fn find(repo: &mut Repo, text: &str) -> Oid {
    match resolve(repo, text, Want::Any) {
        Ok(oid) => oid,
        Err(_) => fail(&format!("нет ревизии {text}")),
    }
}

fn fail(message: &str) -> ! {
    eprintln!("{message}");
    std::process::exit(128)
}

fn good<T>(value: Result<T, String>) -> T {
    match value {
        Ok(value) => value,
        Err(message) => fail(&message),
    }
}

fn spec(repo: &Repo, paths: &[String]) -> Pathspec {
    good(Pathspec::parse(
        paths,
        &repo.prefix,
        repo.work_tree.as_deref(),
        &repo.git_dir,
    ))
}

/// Что печатать о каждом изменённом файле.
struct Form<'a> {
    kind: &'a str,
    context: usize,
    prefix: &'a str,
}

fn write_changes(
    repo: &mut Repo,
    differ: &mut Differ,
    (old, new): (&Oid, &Oid),
    form: &Form,
    out: &mut dyn Write,
) -> std::io::Result<()> {
    let all = spec(repo, &[]);
    let renames = if form.kind == "patch" {
        Renames::Configured
    } else {
        Renames::Always
    };
    let cut = form.prefix.len();
    for change in good(differ.changes(repo, old, new, &all, form.prefix, renames)) {
        let is_moved = change.old_path != change.path;
        match form.kind {
            "status" => {
                write!(out, "{}", change.status.letter())?;
                if change.score > 0 {
                    write!(out, "{:03}", change.score as u64 * 100 / 60_000)?;
                }
                out.write_all(b"\0")?;
                if is_moved {
                    out.write_all(&change.old_path[cut..])?;
                    out.write_all(b"\0")?;
                }
                out.write_all(&change.path[cut..])?;
                out.write_all(b"\0")?;
            }
            "numstat" => {
                let stat = match good(differ.stat(repo, &change)) {
                    Some(stat) => stat,
                    None => continue,
                };
                match stat.lines {
                    Some((added, deleted)) => write!(out, "{added}\t{deleted}\t")?,
                    None => write!(out, "-\t-\t")?,
                }
                if is_moved {
                    out.write_all(b"\0")?;
                    out.write_all(&change.old_path[cut..])?;
                    out.write_all(b"\0")?;
                }
                out.write_all(&change.path[cut..])?;
                out.write_all(b"\0")?;
            }
            _ => {
                let patch = good(differ.patch(repo, &change, form.context, form.prefix));
                out.write_all(&patch)?;
            }
        }
    }
    Ok(())
}

fn text_of(request: &Json, name: &str) -> Option<String> {
    let value = request.get(name)?;
    value.as_str().map(|text: &str| text.to_string())
}

fn answer(repo: &GitRepo, request: &Json) -> Json {
    let tool = text_of(request, "tool").unwrap_or_default();
    let args = request.get("args").unwrap_or(&Json::Null);
    let reply = match ci_git::call(repo, &tool, args, &Limits::standard()) {
        Some(reply) => reply,
        None => fail(&format!("нет инструмента {tool}")),
    };
    Json::Object(vec![
        ("text".to_string(), Json::String(reply.text)),
        ("is_error".to_string(), Json::Bool(reply.is_error)),
    ])
}

fn index_of(root: &str) -> Index {
    let built = ci_index::build_index(root, &ci_index::default_options());
    good(built.map_err(|error| format!("{error:?}")))
}

/// Строки stdin: `{"root","git_path","alias","tool","args","language"}` — на каждую ответ
/// инструмента. С папкой `onec` — один репозиторий 1С, остальным индекс строится, когда
/// просят точки входа.
fn serve(onec: Option<&str>) -> std::io::Result<()> {
    let built = onec.map(index_of).unwrap_or_default();
    let mut data = if onec.is_some() {
        ci_bsl::build(&built)
    } else {
        Default::default()
    };
    let terms = ci_bsl_graph::terms::procedure_terms(&built, &mut data);
    let data = ci_bsl_store::build(&data, &terms, &[0; 32], &[])?;
    let mut indexes: BTreeMap<String, Index> = BTreeMap::new();
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lines() {
        let request = match Json::parse(&line?) {
            Ok(request) => request,
            Err(_) => fail("не JSON"),
        };
        let alias = text_of(&request, "alias").unwrap_or_default();
        let git_path = text_of(&request, "git_path");
        let reply = if onec.is_some() {
            let bsl = BslRepo {
                alias: &alias,
                index: &built,
                data: &data,
            };
            let repo = GitRepo {
                alias: &alias,
                index: &built,
                git_path: git_path.as_deref(),
                language: "bsl",
                bindings: &bsl,
                modules: data.modules(),
            };
            answer(&repo, &request)
        } else {
            let root = text_of(&request, "root").unwrap_or_default();
            let args = request.get("args").unwrap_or(&Json::Null);
            let is_walk = args.get("include_entry_points") == Some(&Json::Bool(true));
            if is_walk && !indexes.contains_key(&root) {
                indexes.insert(root.clone(), index_of(&root));
            }
            let empty = Index::build(root.clone(), Vec::new());
            let repo = GitRepo {
                alias: &alias,
                index: indexes.get(&root).unwrap_or(&empty),
                git_path: git_path.as_deref(),
                language: &text_of(&request, "language").unwrap_or_default(),
                bindings: &NoBindings,
                modules: &[],
            };
            answer(&repo, &request)
        };
        writeln!(out, "{}", reply.to_text())?;
        out.flush()?;
    }
    Ok(())
}

/// Строки stdin: пути к файлам — на каждый объявления, которые видит порт.
fn declarations() -> std::io::Result<()> {
    let languages: Vec<String> = LANGUAGES.iter().map(|name| name.to_string()).collect();
    for line in std::io::stdin().lock().lines() {
        let path = line?;
        let mut out = String::new();
        if let Some(language) = ci_index::kinds::parser_for(&path, &languages) {
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            for d in ci_git::functions::declarations(language, &text, &path) {
                let place = format!("{}|{}", d.line_start, d.line_end);
                out.push_str(&format!("{}|{:?}|{place};", d.name, d.qualified_name));
            }
        }
        println!("{out}");
    }
    Ok(())
}

fn objects(repo: &mut Repo, out: &mut dyn Write) -> std::io::Result<()> {
    for oid in repo.odb.all() {
        let name = oid.to_hex();
        match repo.odb.read_exact(&oid) {
            Ok(object) => {
                writeln!(out, "{name} {} {}", object.kind.name(), object.data.len())?;
                out.write_all(&object.data)?;
                out.write_all(b"\n")?;
            }
            Err(ReadError::Missing) => writeln!(out, "{name} missing")?,
            Err(error) => writeln!(out, "{name} {error:?}")?,
        }
    }
    Ok(())
}

fn history(repo: &mut Repo, args: &[String], fields: bool, out: &mut dyn Write) {
    let start = find(repo, &args[0]);
    let paths = spec(repo, &args[1..]);
    let mut walk = good(History::new(repo, &start, &paths));
    let length = abbrev_length(repo);
    while let Some(oid) = good(walk.next(repo)) {
        let mut line = oid.to_hex().into_bytes();
        if fields {
            let object = match repo.odb.read(&oid) {
                Ok(object) => object,
                Err(error) => fail(&format!("{error:?}")),
            };
            let details = good(ci_git::object::parse_details(&object.data));
            let short = repo.odb.abbreviate(&oid, length);
            for part in [
                short.as_bytes(),
                details.date.as_bytes(),
                &details.author,
                &details.subject,
            ] {
                line.push(0x1f);
                line.extend_from_slice(part);
            }
        }
        line.push(b'\n');
        if out.write_all(&line).is_err() {
            return;
        }
    }
}

/// То же, что `git log --diff-merges=first-parent` с видом вывода `form`.
fn stream(repo: &mut Repo, start: &str, form: &Form, out: &mut dyn Write) -> std::io::Result<()> {
    let start = find(repo, start);
    let all = spec(repo, &[]);
    let mut walk = good(History::new(repo, &start, &all));
    let mut differ = good(Differ::new(repo));
    while let Some(oid) = good(walk.next(repo)) {
        write!(out, "\0\x01{}\n", oid.to_hex())?;
        let mut trees = Vec::new();
        if let Some(commit) = repo.commit(&oid) {
            trees.push(commit.tree);
            if let Some(parent) = commit.parents.first() {
                trees.push(tree_of(repo, parent).unwrap_or_else(|| fail("нет родителя")));
            }
        }
        if let [new, old] = trees.as_slice() {
            write_changes(repo, &mut differ, (old, new), form, out)?;
        }
    }
    Ok(())
}

/// Строки stdin: «старый новый».
fn pairs(repo: &mut Repo, kind: &str, context: usize, out: &mut dyn Write) -> std::io::Result<()> {
    let prefix = repo.prefix.clone();
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        let mut trees = Vec::new();
        for name in line.split(' ') {
            let oid = find(repo, name);
            trees.push(tree_of(repo, &oid).unwrap_or_else(|| fail(name)));
        }
        write!(out, "\0\x01{line}\n")?;
        let mut differ = good(Differ::new(repo));
        let form = Form {
            kind,
            context,
            prefix: &prefix,
        };
        write_changes(repo, &mut differ, (&trees[0], &trees[1]), &form, out)?;
    }
    Ok(())
}

fn revisions(repo: &mut Repo, out: &mut dyn Write) -> std::io::Result<()> {
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text)?;
    for item in text.split('\0') {
        let found = verify(repo, item).unwrap_or_else(|| "-".to_string());
        write!(out, "{found}\0")?;
    }
    Ok(())
}

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let command = match args.get(1) {
        Some(command) => command.as_str(),
        None => {
            fail("probe all|rev|log|fields|stream|pairs РЕПОЗИТОРИЙ …, probe serve|serve1c|decls")
        }
    };
    match command {
        "serve" => return serve(None),
        "serve1c" => return serve(Some(&args[2])),
        "decls" => return declarations(),
        _ => {}
    }
    let mut repo = good(Repo::open(&args[2]));
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    match command {
        "all" => objects(&mut repo, &mut out)?,
        "rev" => revisions(&mut repo, &mut out)?,
        "log" | "fields" => history(&mut repo, &args[3..], command == "fields", &mut out),
        // stream НАЧАЛО КОНТЕКСТ ВИД
        "stream" => {
            let context = args[4].parse().unwrap_or(3);
            let form = Form {
                kind: &args[5],
                context,
                prefix: "",
            };
            stream(&mut repo, &args[3], &form, &mut out)?;
        }
        // pairs ВИД КОНТЕКСТ
        "pairs" => pairs(&mut repo, &args[3], args[4].parse().unwrap_or(3), &mut out)?,
        _ => fail("неизвестная команда"),
    }
    out.flush()
}
