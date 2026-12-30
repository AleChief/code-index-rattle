//! Разбор путей и команд: тесты `msys_tests`, `dir_change_tests`, `case_tests`
//! и `sed_awk_tests` оригинала, затем свои.

use ci_guard::commands::contains_path;
use ci_guard::guard::glob_match;
use ci_guard::paths::{
    Root, Roots, fold_path_with, norm_prefix, normalize_dir, normalize_msys_drives,
};
use ci_guard::shell::{
    EXPAND_LIMIT, Lines, Vars, awk_read, dir_change, parse_assignment, sed_read, shell_words,
    split_chain, strip_here_strings, strip_heredocs, strip_prefix_ci,
};

const BASE: &str = "c:/repo/sub";
const HOME: &str = "c:/users/u";

fn changed(part: &str, base: &str, home: Option<&str>, expected: &str) {
    assert_eq!(
        dir_change(part, base, home).as_deref(),
        Some(expected),
        "{part} из {base}"
    );
}

#[test]
fn msys_drives() {
    for (text, expected) in [
        ("/c/loom/foo", "c:/loom/foo"),
        ("grep x /c/loom/crates", "grep x c:/loom/crates"),
        ("c:/loom/foo", "c:/loom/foo"),
        ("/tmp/foo", "/tmp/foo"),
        ("/home/user", "/home/user"),
        ("abc/c/def", "abc/c/def"),
        ("", ""),
        ("/c", "/c"),
        ("/c/", "c:/"),
        ("ж/c/x \"/d/y\"", "жc:/x \"d:/y\""),
    ] {
        assert_eq!(normalize_msys_drives(text), expected, "{text}");
    }
}

#[test]
fn relative_paths_join_base() {
    changed("cd src", BASE, None, "c:/repo/sub/src");
    for part in ["cd src", "pushd src", "cd \"src\"", "cd 'src'", "cd ./src"] {
        changed(part, "c:/repo", None, "c:/repo/src");
    }
}

#[test]
fn dot_dot_is_expanded_up_to_the_root() {
    changed("cd ..", BASE, None, "c:/repo");
    changed("cd ../x", BASE, None, "c:/repo/x");
    changed("cd src/..", "c:/repo", None, "c:/repo");
    changed("cd ../..", "c:/repo", None, "c:");
    changed("cd ..", "c:", None, "c:");
    changed("cd ..", "/", None, "/");
}

#[test]
fn absolute_paths() {
    changed("cd c:/temp", "c:/repo", None, "c:/temp");
    changed("cd /tmp", "c:/repo", None, "/tmp");
    changed("cd \"c:/temp\"", "c:/repo", None, "c:/temp");
    let msys = normalize_msys_drives("/c/temp");
    changed(format!("cd {msys}").as_str(), "c:/repo", None, "c:/temp");
}

#[test]
fn powershell_forms_and_path_keys() {
    for part in [
        "sl c:/temp",
        "push-location c:/temp",
        "set-location -path c:/temp",
        "set-location -literalpath \"c:/temp\"",
        "cd /d c:/temp",
    ] {
        changed(part, "c:/repo", None, "c:/temp");
    }
    // Имя команды и ключ — без учёта регистра, путь остаётся как есть.
    changed("Set-Location -Path /srv/Repo", "/", None, "/srv/Repo");
    changed("CD /D C:/Temp", "c:/repo", None, "C:/Temp");
    changed("cd Src", "/srv/Repo", None, "/srv/Repo/Src");
}

#[test]
fn home_and_bare_change() {
    changed("cd ~", BASE, Some(HOME), "c:/users/u");
    changed("cd ~/p", BASE, Some(HOME), "c:/users/u/p");
    changed("cd ~", BASE, None, "");
    changed("cd ~/p", BASE, None, "");
    changed("cd", BASE, Some(HOME), "c:/users/u");
    changed("cd", BASE, None, "");
    changed("set-location", BASE, Some(HOME), BASE);
    changed("sl", BASE, Some(HOME), BASE);
}

#[test]
fn unknown_directory_abstains() {
    for part in ["cd -", "cd $d", "popd", "pop-location"] {
        changed(part, BASE, None, "");
    }
    changed("cd src", "", None, "");
}

/// Десять тысяч `cd` подряд: каждый складывал путь длиннее прошлого, и хук думал секунды.
#[test]
fn directory_longer_than_the_system_allows_is_unknown() {
    let long = "x/".repeat(2100);
    changed("cd src", format!("/{long}").as_str(), None, "");
    changed(format!("cd {long}").as_str(), "/srv", None, "");
    changed(
        "cd src",
        format!("/{}", &long[..4000]).as_str(),
        None,
        format!("/{}/src", &long[..3999]).as_str(),
    );
}

#[test]
fn not_a_directory_change() {
    for part in ["cdx foo", "pushd2 foo", "ls src", "grep -rn x src", ""] {
        assert_eq!(dir_change(part, BASE, None), None, "{part}");
    }
}

#[test]
fn both_case_rules() {
    assert_eq!(
        fold_path_with("C:/Repo/README.md", true),
        "c:/repo/readme.md"
    );
    assert_eq!(
        fold_path_with("/srv/Repo/README.md", false),
        "/srv/Repo/README.md"
    );
    assert_eq!(strip_prefix_ci("-Path x", "-path "), Some("x"));
    assert_eq!(
        strip_prefix_ci("-LITERALPATH x", "-literalpath "),
        Some("x")
    );
    assert_eq!(strip_prefix_ci("-P", "-path "), None);
    // Граница многобайтного знака не должна ронять разбор.
    assert_eq!(strip_prefix_ci("Путь", "-path "), None);
}

fn roots(paths: &[&str]) -> Roots {
    let mut list = Vec::new();
    for path in paths {
        list.push(Root {
            path: norm_prefix(path),
            alias: String::new(),
        });
    }
    Roots::new(list)
}

#[test]
fn case_sensitive_system() {
    let own = roots(&["/srv/repo"]);
    // Соседний каталог, отличающийся регистром, — другой каталог.
    assert!(own.find("/srv/Repo/src/lib.rs").is_none());
    assert_eq!(own.find("/srv/repo/src/Lib.rs").unwrap().rel, "src/Lib.rs");
    let upper = roots(&["/data/MyRepo"]);
    assert!(upper.find("/data/MyRepo/x.bsl").is_some());
    assert!(upper.find("/data/myrepo/x.bsl").is_none());
    let cyrillic = roots(&["C:/IndexedProject"]);
    let file = "src/Модули/Пример/Module.bsl";
    assert_eq!(
        cyrillic
            .find(format!("C:/IndexedProject/{file}").as_str())
            .unwrap()
            .rel,
        file
    );
}

#[test]
fn nested_root_wins_and_names_do_not_overlap() {
    let list = roots(&["/srv/app", "/srv/app/inner/", "/srv/app-guard"]);
    for (path, root, rel) in [
        ("/srv/app", 0, ""),
        ("/srv/app/", 0, ""),
        ("/srv/app/inner2/x", 0, "inner2/x"),
        ("/srv/app/inner/x", 1, "x"),
        ("/srv/app-guard/x", 2, "x"),
    ] {
        let hit = list.find(path).unwrap();
        assert_eq!((hit.root, hit.rel.as_str()), (root, rel), "{path}");
    }
    assert!(list.find("/srv/application/x").is_none());
    assert!(list.find("").is_none());
    // Каталог из одной буквы в корне выглядит диском MSYS и не узнаётся. Так и в оригинале.
    assert!(roots(&["/r/app"]).find("/r/app/x").is_none());
}

#[test]
fn directories_are_normalized() {
    for (path, expected) in [
        ("/", "/"),
        ("//a/./b/../c/", "/a/c"),
        ("/../..", "/"),
        ("c:/", "c:"),
        ("c:/a/..", "c:"),
        ("a/../..", ""),
        ("Ёлка/./x", "Ёлка/x"),
    ] {
        assert_eq!(normalize_dir(path), expected, "{path}");
    }
}

fn args(cmd: &str) -> Vec<String> {
    let mut words = shell_words(cmd).unwrap();
    words.remove(0);
    words
}

#[test]
fn shell_words_respect_quotes() {
    assert_eq!(
        shell_words("awk 'NR>=2 && NR<$x' \"Папка/Файл.bsl\"").unwrap(),
        ["awk", "NR>=2 && NR<$x", "Папка/Файл.bsl"]
    );
    for cmd in [
        "sed -n 1p f | head",
        "sed -n 1p f > out",
        "sed -n 1p f && ls",
        "sed -n 1p $f",
        "sed -n 1p \"$f\"",
        "sed -n 1p *.bsl",
        "sed -n 1p ~/f",
        "sed -n '1p f",
    ] {
        assert!(shell_words(cmd).is_none(), "{cmd}");
    }
}

#[test]
fn sed_line_reads() {
    let file = "base/Documents/ЗаказКлиента/Ext/ObjectModule.bsl";
    for (cmd, lines) in [
        ("sed -n '1,2p'", Lines::Range(1, Some(2))),
        ("sed -n 5p", Lines::Range(5, Some(5))),
        ("sed -n '10,$p'", Lines::Range(10, None)),
        ("sed --quiet -e '3,4p'", Lines::Range(3, Some(4))),
        ("sed 7q", Lines::Range(1, Some(7))),
        ("sed -n '$p'", Lines::Last(1)),
    ] {
        let read = sed_read(&args(format!("{cmd} {file}").as_str()));
        assert_eq!(read, Some((lines, file.to_string())), "{cmd}");
    }
}

#[test]
fn sed_edits_and_other_scripts_abstain() {
    for cmd in [
        "sed -i 's/a/b/' f",
        "sed -i '1,2p' f",
        "sed --in-place '1,2p' f",
        "sed --in-place=.bak -n '1,2p' f",
        "sed -ni.bak '1,2p' f",
        "sed -n -i '1,2p' f",
        "sed 's/a/b/' f",
        "sed -n '/x/p' f",
        "sed -n '1,2p' f g",
        "sed -n '1,2p'",
        "sed -n 1q f",
        "sed -f script f",
    ] {
        assert!(sed_read(&args(cmd)).is_none(), "{cmd}");
    }
}

#[test]
fn awk_line_reads() {
    for (cmd, lines) in [
        ("awk 'NR<3' f", Lines::Range(1, Some(2))),
        ("awk 'NR <= 3' f", Lines::Range(1, Some(3))),
        ("awk 'NR==5' f", Lines::Range(5, Some(5))),
        ("awk 'NR>=10 && NR<=20' f", Lines::Range(10, Some(20))),
        ("awk 'NR>1&&NR<4{print $0}' f", Lines::Range(2, Some(3))),
        ("awk 'NR==2,NR==4' f", Lines::Range(2, Some(4))),
        ("awk 'NR>3' f", Lines::Range(4, None)),
        ("awk 1 f", Lines::All),
        ("awk '{print}' f", Lines::All),
        ("awk '{ print $0 }' f", Lines::All),
    ] {
        assert_eq!(
            awk_read(&args(cmd)),
            Some((lines, "f".to_string())),
            "{cmd}"
        );
    }
}

#[test]
fn awk_other_programs_abstain() {
    for cmd in [
        "awk '{print $1}' f",
        "awk -F: 'NR<3' f",
        "awk -v n=3 'NR<n' f",
        "awk -f prog.awk f",
        "awk -i inplace 'NR<3' f",
        "awk '' f",
        "awk 'NR<3' f g",
        "awk '/x/' f",
        "awk 'NR<3 || NR>5' f",
        "awk 'NR>9223372036854775807' f",
        "awk 'NR>9223372036854775808' f",
    ] {
        assert!(awk_read(&args(cmd)).is_none(), "{cmd}");
    }
}

#[test]
fn chains_split_outside_quotes_and_stop_at_a_pipe() {
    assert_eq!(
        split_chain("a && b || c; d\ne"),
        ["a ", " b ", " c", " d", "e"]
    );
    assert_eq!(
        split_chain("grep 'x|y;z' f | grep q; ls"),
        ["grep 'x|y;z' f "]
    );
    assert_eq!(split_chain("a & b 2>&1"), ["a & b 2>&1"]);
    assert_eq!(
        split_chain("echo \"не закрыта && ls"),
        ["echo \"не закрыта && ls"]
    );
    assert_eq!(split_chain(""), [""]);
}

#[test]
fn heredoc_and_here_string_bodies_are_data() {
    let cmd = "git commit -F - <<'к м'\nls src\nк м\nls out";
    assert_eq!(strip_heredocs(cmd), "git commit -F - <<'к м'\nls out");
    assert_eq!(strip_heredocs("cat <<-EOF\nx\n\tEOF\ny"), "cat <<-EOF\ny");
    assert_eq!(strip_heredocs("grep x <<< EOF\nls"), "grep x <<< EOF\nls");
    assert_eq!(strip_heredocs("cat <<EOF\nне закрыт"), "cat <<EOF");
    assert_eq!(strip_here_strings("$m = @'\ndir x\n'@\nls"), "$m = @'\nls");
}

#[test]
fn assignments_and_substitution() {
    let read = |text: &str, is_powershell: bool| match parse_assignment(text, is_powershell) {
        Some((name, value)) => format!("{name}={value}"),
        None => String::new(),
    };
    assert_eq!(read("root=\"/c/a b\"", false), "root=/c/a b");
    assert_eq!(read("$p = 'x'", true), "p=x");
    for text in [
        "root = x",
        "a=$b",
        "a=x y",
        "a=",
        "a-b=x",
        "имя=x",
        "\"=\"",
        "a=\"`b`\"",
    ] {
        assert_eq!(read(text, false), "", "{text}");
    }
    let mut vars = Vars::default();
    vars.set("a".to_string(), "1".to_string());
    vars.set("ab".to_string(), "2".to_string());
    vars.set("a".to_string(), "3".to_string());
    assert_eq!(vars.expand("$a $ab ${a}b $c $a1 $"), "3 2 3b $c $a1 $");
}

/// Тест оригинала `expansion_is_bounded`: подстановка удваивает текст на каждом шаге, и шестьдесят
/// звеньев дали бы эксабайт.
#[test]
fn substitution_is_bounded() {
    let mut vars = Vars::default();
    vars.set("v0".to_string(), "xx".to_string());
    for step in 1..60 {
        let value = vars.expand(&format!("$v{0}$v{0}", step - 1));
        assert!(value.len() <= EXPAND_LIMIT);
        vars.set(format!("v{step}"), value);
    }
    assert!(vars.expand("cat $v59").contains('$'));
}

#[test]
fn prefix_is_matched_on_a_path_boundary() {
    assert!(contains_path("grep x /r/app/src", "/r/app"));
    assert!(contains_path("grep x \"/r/app\"", "/r/app"));
    assert!(contains_path("/r/app-guard /r/app", "/r/app"));
    assert!(!contains_path("grep x /r/app-guard/src", "/r/app"));
    // Каталог конфига может начинаться с многобайтного знака: оригинал здесь паниковал.
    assert!(!contains_path("grep x ёж-2", "ёж"));
    assert!(contains_path("grep x ёж-2 ёж", "ёж"));
    // Совпадения перекрываются.
    assert!(contains_path("a/a/ab a/a/a/a/a", "a/a/a/a"));
    assert!(contains_path("/a/a/a", "/a/a"));
}

#[test]
fn simple_masks() {
    for (pattern, text, expected) in [
        ("*.tmp", "a.tmp", true),
        ("*_run_*.json", "report_run_2026.json", true),
        ("*_run_*.json", "report.json", false),
        ("a", "a", true),
        ("a*", "ba", false),
        ("*", "", true),
        ("Ё*ж", "Ёлка-ж", true),
        ("a*b", "ab c", false),
    ] {
        assert_eq!(glob_match(pattern, text), expected, "{pattern} {text}");
    }
}

/// Подстановка оригинала: на каждом `$` пробуются все имена.
fn expand_simply(text: &str, vars: &[(String, String)]) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('$') {
        out.push_str(&rest[..at]);
        let tail = &rest[at + 1..];
        let hit = vars.iter().find_map(|(name, value)| {
            let braced = tail.strip_prefix(format!("{{{name}}}").as_str());
            let bare = tail
                .strip_prefix(name.as_str())
                .filter(|after| !after.starts_with(|c: char| c.is_alphanumeric() || c == '_'));
            braced.or(bare).map(|after| (value.as_str(), after))
        });
        let (value, after) = hit.unwrap_or(("$", tail));
        out.push_str(value);
        rest = after;
    }
    out + rest
}

#[test]
fn only_used_names_are_substituted_and_nothing_else_changes() {
    let mut seed = 1u64;
    let mut next = |most: usize| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) as usize % most
    };
    let names = ["a", "b", "ab", "aB", "a1", "abc", "_", "b_a"];
    let pieces = [
        "$", "$", "$", "{", "}", "a", "b", "ab", "c", "_", "1", "B", " ", "${a}", "${ab}", "ы",
    ];
    for _ in 0..20_000 {
        let mut simple = Vec::new();
        let mut vars = Vars::default();
        for name in names {
            if next(2) == 0 {
                let mut value = String::new();
                for _ in 0..next(4) {
                    value.push_str(["a", "b", "{", "}", "_", "ab", "1"][next(7)]);
                }
                vars.set(name.to_string(), value.clone());
                simple.push((name.to_string(), value));
            }
        }
        let mut text = String::new();
        for _ in 0..next(12) {
            text.push_str(pieces[next(pieces.len())]);
        }
        let expected = expand_simply(&text, &simple);
        assert_eq!(vars.expand(&text), expected, "{text} {simple:?}");
    }
}

#[test]
fn many_unused_names_do_not_slow_the_guard_down() {
    let mut vars = Vars::default();
    for i in 0..5000 {
        vars.set(format!("a{i}"), "1".to_string());
    }
    let begin = std::time::Instant::now();
    for _ in 0..30_000 {
        assert_eq!(vars.expand("$"), "$");
        assert_eq!(vars.expand("$b7"), "$b7");
    }
    assert!(begin.elapsed() < std::time::Duration::from_secs(2));
}
