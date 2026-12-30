//! Повреждённые и враждебные данные: ни паники, ни зависания, ни лишней памяти.

mod common;

use ci_git::inflate::{InflateError, inflate_exact, inflate_loose, inflate_prefix};
use ci_git::odb::{MAX_OBJECT, ReadError};
use ci_git::oid::Oid;
use ci_git::pack::apply_delta;
use ci_git::paged::PagedFile;
use ci_git::repo::Repo;
use ci_git::sha1::object_id;
use common::writer::{Link, branch, commit_data, delta, entry, init, loose, stored, tree_data};
use common::{Folder, ask, at, golden_repos, json, reply, str_at, writer};
use std::time::Instant;

fn exact(stream: &[u8], size: usize) -> Result<Vec<u8>, InflateError> {
    let mut file = PagedFile::from_bytes(stream.to_vec());
    inflate_exact(&mut file, 0, stream.len() as u64, size)
}

fn hex(text: &str) -> Vec<u8> {
    let text: Vec<u8> = text.bytes().filter(|b: &u8| *b != b' ').collect();
    let mut out = Vec::new();
    for pair in text.chunks(2) {
        out.push(u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap());
    }
    out
}

/// Потоки настоящего zlib: с фиксированными кодами и с таблицей кодов.
const FIXED: &str = "7801bbb0e462f385bd17765d6cbbb0e362bfc2858540ee1e20dca0a1a97061d2857d17b65fd874b1e1c2868b \
    4d0a86d60a17660145f65ed80a548da4efc20eae0b83ca1806462666165636760e4e2e6e1e5e3e7e01412161 \
    11513171094929691959397905452565155535750d4d2d6d1d5d3d7d03432363135333730b4b2b6b1b5b3b7b \
    0011c19373";
const DYNAMIC: &str = "78da1d51390ec03008db79052f40bc87cd83d7b0f8ffaaa9542909c507868df71e1e19530561d0c44854ae2a \
    97782054e4a8f916a9c2b2277366d850c43697eccae821803710c12cc43ea52bc1319379fce89329d0ef1133 \
    b82255a67d811e0b1c411c28e221baa7e996358f79f5fecba459c0bf046abaf3d1b0ec7dae9ada963d816753 \
    fe6d5634da32bc897816dc6c328b185de7ed2641b9d58988eb110d8d336e4c4fd8a7db8d7da63a8fe4cf2d0d \
    1826f6412764d8dad83ba7756a0c6c057161cc5b96cb7a714ed71f156eebe39aeb379071cfbf92ea74dc0da4 \
    7715e33c488735c7c29df3c2767827aff24895296dfcf778bb663808aaff794aba4014797ed62b7430176b3a \
    49f67a7f35d8fb6952279113ebb558cef013c3ab6308f97ac687ff2a7b9dfa213e2aefc87e";

fn fixed_text() -> Vec<u8> {
    let mut text = "Функция Сумма() Возврат 1; КонецФункции\n"
        .repeat(3)
        .into_bytes();
    text.extend(0..64u8);
    text
}

fn dynamic_text() -> Vec<u8> {
    let mut seed = 1u32;
    let mut text = Vec::new();
    for _ in 0..600 {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        text.push(b"aaaaeeett on.\n0Z"[(seed >> 16) as usize % 16]);
    }
    text
}

/// Пишет биты потока deflate: коды — старшим битом вперёд.
struct Bits {
    out: Vec<u8>,
    count: usize,
}

impl Bits {
    fn code(&mut self, code: u32, length: u32) {
        for place in (0..length).rev() {
            if self.count % 8 == 0 {
                self.out.push(0);
            }
            let last = self.out.len() - 1;
            self.out[last] |= (code >> place & 1) as u8 * (1 << (self.count % 8));
            self.count += 1;
        }
    }
}

#[test]
fn every_broken_stream_is_refused() {
    let plain = b"the quick brown fox\n".repeat(40);
    let streams = [
        (stored(&plain), plain),
        (hex(FIXED), fixed_text()),
        (hex(DYNAMIC), dynamic_text()),
    ];
    for (good, text) in streams {
        assert_eq!(exact(&good, text.len()).unwrap(), text);
        assert!(exact(&good, text.len() - 1).is_err());
        assert!(exact(&good, text.len() + 1).is_err());
        for cut in 0..good.len() {
            assert!(exact(&good[..cut], text.len()).is_err(), "обрыв на {cut}");
        }
        for place in 0..good.len() {
            for bit in 0..8 {
                let mut bad = good.clone();
                bad[place] ^= 1 << bit;
                // Без ошибки может остаться только то, что не изменило вывод.
                if let Ok(out) = exact(&bad, text.len()) {
                    assert_eq!(out, text, "байт {place}, бит {bit}");
                }
            }
        }
    }
}

#[test]
fn malformed_deflate_blocks_are_refused() {
    let cases = [
        ("неизвестный вид блока", "7801 07"),
        (
            "длина несжатого блока не сходится",
            "7801 01 0500 0000 6162636465",
        ),
        ("нужен словарь", "7820 01 0000 ffff 00000001"),
        ("окно больше 32 КБ", "881c 01 0000 ffff 00000001"),
        ("ссылка раньше начала", "7801 4b 04 42 00"),
        ("неизвестное расстояние", "7801 4b 04 3e 00"),
        ("неизвестная длина", "7801 1b 03 00"),
        (
            "пустая таблица длин",
            "7801 05 0000000000000000000000000000",
        ),
        ("слишком много кодов", "7801 fd ff ff ff ff ff ff ff ff"),
    ];
    for (name, stream) in cases {
        let mut stream = hex(stream);
        stream.extend_from_slice(&[0; 8]);
        let found = exact(&stream, 8);
        assert!(
            matches!(found, Err(InflateError::Corrupt(_))),
            "{name}: {found:?}"
        );
    }
}

#[test]
fn streams_never_write_more_than_promised() {
    // Один байт и миллион ссылок на него по 258 байт: 1,6 МБ дают 258 МБ.
    let mut bits = Bits {
        out: vec![0x78, 0x01],
        count: 0,
    };
    bits.code(0b110, 3);
    bits.code(0x30, 8);
    for _ in 0..1_000_000 {
        bits.code(0b1100_0101, 8);
        bits.code(0, 5);
    }
    let bomb = bits.out;
    let mut file = PagedFile::from_bytes(bomb.clone());
    let started = Instant::now();
    assert!(inflate_exact(&mut file, 0, bomb.len() as u64, 10).is_err());
    assert_eq!(
        inflate_prefix(&mut file, 0, bomb.len() as u64, 32).unwrap(),
        [0; 32]
    );
    assert!(started.elapsed().as_secs() < 5);
    // Объявленный размер больше предела: до чтения содержимого дело не доходит.
    for size in [
        "1099511627776",
        "18446744073709551615",
        "18446744073709551616",
        "-1",
        "x",
        "",
    ] {
        let whole = format!("blob {size}\0abc").into_bytes();
        let mut file = PagedFile::from_bytes(stored(&whole));
        assert!(inflate_loose(&mut file, MAX_OBJECT).is_err(), "{size}");
    }
    // Обещано 3 байта, в потоке — мегабайт.
    let mut whole = b"blob 3\0".to_vec();
    whole.extend_from_slice(&vec![b'a'; 1 << 20]);
    let mut file = PagedFile::from_bytes(stored(&whole));
    assert!(inflate_loose(&mut file, MAX_OBJECT).is_err());
}

#[test]
fn deltas_stay_inside_their_base() {
    let base = b"0123456789";
    let good = delta(10, 7, &[0x90, 5, 2, b'a', b'b']);
    assert_eq!(apply_delta(base, &good, 100).unwrap(), b"01234ab");
    let cases = [
        ("не та основа", delta(11, 5, &[0x90, 5])),
        ("копия за концом", delta(10, 5, &[0x91, 8, 5])),
        (
            "копия далеко за концом",
            delta(10, 5, &[0xff, 255, 255, 255, 255, 255, 255, 255]),
        ),
        ("короче обещанного", delta(10, 9, &[0x90, 5])),
        ("длиннее обещанного", delta(10, 4, &[0x90, 5])),
        ("команда ноль", delta(10, 5, &[0, 0x90, 5])),
        ("обрыв вставки", delta(10, 5, &[5, b'a'])),
        ("обрыв копии", delta(10, 5, &[0x91])),
        ("размер больше предела", delta(10, 101, &[0x90, 5])),
        (
            "размер на 2^63",
            vec![10, 255, 255, 255, 255, 255, 255, 255, 255, 255, 127],
        ),
        ("пусто", Vec::new()),
    ];
    for (name, delta) in cases {
        assert!(apply_delta(base, &delta, 100).is_none(), "{name}");
    }
}

#[test]
fn delta_loops_and_long_chains_end() {
    let folder = Folder::new("chains");
    init(&folder, "a/.git");
    let (one, two) = (object_id("blob", b"1"), object_id("blob", b"2"));
    let same = delta(5, 5, &[0x90, 5]);
    writer::pack(
        &folder,
        "a/.git",
        "loop",
        &[
            (one, entry(7, same.len(), Link::Named(two), &same)),
            (two, entry(7, same.len(), Link::Named(one), &same)),
        ],
    );
    // Цепочка длиннее любой, какую делает git: 4095 звеньев — его предел.
    let mut long = vec![(object_id("blob", b"x"), entry(3, 5, Link::None, b"01234"))];
    for number in 0..20_000u32 {
        let back = long[long.len() - 1].1.len() as u64;
        let oid = object_id("tag", &number.to_be_bytes());
        long.push((oid, entry(6, same.len(), Link::Offset(back), &same)));
    }
    let (near, far) = (long[4095].0, long[20_000].0);
    writer::pack(&folder, "a/.git", "long", &long);
    let mut repo = Repo::open(&folder.at("a")).unwrap();
    assert_eq!(repo.odb.read_exact(&one).unwrap_err(), ReadError::Corrupt);
    assert!(repo.odb.info(&two).is_none());
    assert_eq!(
        repo.odb.read_exact(&near).unwrap().data.as_slice(),
        b"01234"
    );
    let _ = repo.odb.read_exact(&far);
}

#[test]
fn references_and_folders_that_point_to_themselves() {
    let folder = Folder::new("loops");
    init(&folder, "a/.git");
    let blob = loose(&folder, "a/.git", "blob", b"x");
    let tree = loose(
        &folder,
        "a/.git",
        "tree",
        &tree_data(&[("100644", "f", blob)]),
    );
    let commit = loose(
        &folder,
        "a/.git",
        "commit",
        &commit_data(&tree, &[], 5, "а"),
    );
    branch(&folder, "a/.git", "main", &commit);
    folder.write("a/.git/refs/heads/loop", b"ref: refs/heads/loop\n");
    folder.write(
        "a/.git/objects/info/alternates",
        b"../objects\n../../.git/objects\n",
    );
    let root = folder.at("a");
    let log = ask(&root, "git_log", r#"{"repo":"demo","rev":"main"}"#);
    assert_eq!(str_at(&log, "commits.0.subject"), "а");
    let log = ask(&root, "git_log", r#"{"repo":"demo","rev":"loop"}"#);
    assert!(str_at(&log, "error").contains("loop"), "{}", log.to_text());

    // `.git` — файл, который указывает сам на себя, и config, который включает себя.
    folder.write("b/.git", b"gitdir: ../b/.git\n");
    let log = ask(&folder.at("b"), "git_log", r#"{"repo":"demo"}"#);
    assert!(log.get("error").is_some());
    folder.write("a/.git/config", b"[include]\n\tpath = config\n");
    let log = ask(&root, "git_log", r#"{"repo":"demo"}"#);
    assert!(log.get("error").is_some());
}

/// Подмены объектов позволяют то, чего нельзя сделать без них: круг в истории и папку
/// внутри самой себя.
#[test]
fn replaced_objects_make_no_endless_walk() {
    let folder = Folder::new("replace");
    let git = "a/.git";
    init(&folder, git);
    let blob = loose(&folder, git, "blob", b"x");
    let inner = loose(&folder, git, "tree", &tree_data(&[("100644", "f", blob)]));
    let nested = tree_data(&[("100644", "f", blob), ("40000", "s", inner)]);
    let nested = loose(&folder, git, "tree", &nested);
    let replace = format!("{git}/refs/replace/{}", inner.to_hex());
    folder.write(&replace, format!("{}\n", nested.to_hex()).as_bytes());
    let empty = loose(&folder, git, "tree", b"");
    let first = loose(&folder, git, "commit", &commit_data(&empty, &[], 5, "а"));
    let second = loose(
        &folder,
        git,
        "commit",
        &commit_data(&nested, &[first], 6, "б"),
    );
    let circle = loose(
        &folder,
        git,
        "commit",
        &commit_data(&empty, &[second], 7, "в"),
    );
    branch(&folder, git, "main", &second);
    let root = folder.at("a");
    let started = Instant::now();
    let args = json(r#"{"repo":"demo","from":"HEAD~1","to":"HEAD"}"#);
    let changed = reply(&root, None, "git_changed_files", &args);
    assert!(json(&changed.text).get("error").is_some());
    let replace = format!("{git}/refs/replace/{}", first.to_hex());
    folder.write(&replace, format!("{}\n", circle.to_hex()).as_bytes());
    let log = ask(&root, "git_log", r#"{"repo":"demo"}"#);
    assert!(at(&log, "commits.0").get("subject").is_some());
    assert!(started.elapsed().as_secs() < 60, "{:?}", started.elapsed());
}

/// Подмена, которую не прочитать, делает объект недоступным: показать вместо замены исходный
/// объект — значит ответить неверно.
#[test]
fn a_broken_replacement_hides_the_object() {
    let folder = golden_repos("replacement");
    let names = std::fs::read_dir(folder.path.join("main/.git/refs/replace")).unwrap();
    let name = names.last().unwrap().unwrap().path();
    let good = std::fs::read(&name).unwrap();
    let args = r#"{"repo":"demo","path":"tool.py"}"#;
    let shown = ask(&folder.at("main"), "git_show_file", args);
    assert!(str_at(&shown, "content").contains("replaced"));
    for bad in [
        &good[..20],
        b"",
        b"0000000000000000000000000000000000000001\n",
    ] {
        std::fs::write(&name, bad).unwrap();
        let shown = ask(&folder.at("main"), "git_show_file", args);
        assert!(shown.get("error").is_some(), "{}", shown.to_text());
    }
}

/// Переменная окружения сервера отменяет подмены, как у самого git. Окружение своего процесса
/// общее с соседними тестами, поэтому тест запускает сам себя.
#[test]
fn an_inherited_variable_turns_replacements_off() {
    let name = "GIT_NO_REPLACE_OBJECTS";
    if std::env::var_os(name).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "an_inherited_variable_turns_replacements_off"])
            .env(name, "1")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{text}");
        assert!(text.contains("1 passed"), "{text}");
        return;
    }
    let folder = golden_repos("no-replacement");
    let args = r#"{"repo":"demo","path":"tool.py"}"#;
    let shown = ask(&folder.at("main"), "git_show_file", args);
    let content = str_at(&shown, "content");
    assert!(
        !content.is_empty() && !content.contains("replaced"),
        "{content}"
    );
}

/// Небольшие деревья, которые многократно ссылаются друг на друга, описывают 10^12 файлов.
#[test]
fn a_tree_bomb_is_refused_in_time() {
    let folder = Folder::new("trees");
    let git = "a/.git";
    init(&folder, git);
    let mut below = loose(&folder, git, "blob", b"x");
    let names: Vec<String> = (0..10).map(|n: i32| n.to_string()).collect();
    for level in 0..12 {
        let mode = if level == 0 { "100644" } else { "40000" };
        let entries: Vec<(&str, &str, Oid)> = names
            .iter()
            .map(|name: &String| (mode, name.as_str(), below))
            .collect();
        below = loose(&folder, git, "tree", &tree_data(&entries));
    }
    let empty = loose(&folder, git, "tree", b"");
    let first = loose(&folder, git, "commit", &commit_data(&empty, &[], 5, "а"));
    let second = loose(
        &folder,
        git,
        "commit",
        &commit_data(&below, &[first], 6, "б"),
    );
    branch(&folder, git, "main", &second);
    let changed = ask(
        &folder.at("a"),
        "git_changed_files",
        r#"{"repo":"demo","from":"HEAD~1"}"#,
    );
    assert!(changed.get("error").is_some());
}

/// Каждый проход портит один файл настоящего репозитория и спрашивает инструменты.
#[test]
fn no_changed_byte_breaks_the_reader() {
    let folder = golden_repos("bytes");
    let whole = {
        let mut repo = Repo::open(&folder.at("main")).unwrap();
        let names = repo.odb.all();
        assert!(names.len() > 60, "объектов {}", names.len());
        names
    };
    let objects = folder.path.join("main/.git/objects");
    let mut files = Vec::new();
    for entry in std::fs::read_dir(objects.join("pack")).unwrap() {
        files.push(entry.unwrap().path());
    }
    for part in std::fs::read_dir(&objects).unwrap() {
        let part = part.unwrap().path();
        if part.file_name().unwrap().len() == 2 {
            for entry in std::fs::read_dir(part).unwrap() {
                files.push(entry.unwrap().path());
            }
        }
    }
    for name in ["packed-refs", "HEAD", "config", "index", "refs/heads/main"] {
        files.push(folder.path.join("main/.git").join(name));
    }
    let mut seed = 1u32;
    let mut random = |below: usize| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (seed >> 8) as usize % below
    };
    let calls = [
        ("git_log", r#"{"repo":"demo","path":"src","limit":50}"#),
        (
            "git_changed_files",
            r#"{"repo":"demo","from":"HEAD~4","to":"HEAD"}"#,
        ),
        (
            "git_diff",
            r#"{"repo":"demo","path":"tool.py","from":"v1","to":"HEAD"}"#,
        ),
    ];
    let root = folder.at("main");
    for number in 0..500 {
        let path = &files[number % files.len()];
        let good = std::fs::read(path).unwrap();
        let mut bad = good.clone();
        match number % 5 {
            0 => bad.truncate(random(good.len().max(1))),
            1 => bad.extend_from_slice(&[0xff; 40]),
            _ if bad.is_empty() => {}
            2 => {
                let place = random(bad.len());
                bad[place] = 0xff;
            }
            _ => {
                let place = random(bad.len());
                bad[place] ^= 1 << random(8);
            }
        }
        std::fs::write(path, &bad).unwrap();
        if let Ok(mut repo) = Repo::open(&root) {
            for oid in &whole {
                let _ = repo.odb.info(oid);
                if let Ok(object) = repo.odb.read_checked(oid) {
                    let real = repo.odb.replaced(oid).unwrap();
                    assert_eq!(object_id(object.kind.name(), &object.data), real);
                }
            }
            let _ = repo.odb.all();
        }
        let (tool, args) = calls[number % calls.len()];
        let answer = reply(&root, None, tool, &json(args));
        assert!(!answer.is_error);
        json(&answer.text);
        std::fs::write(path, &good).unwrap();
    }
}
