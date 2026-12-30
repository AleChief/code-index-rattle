//! Тесты оригинала `explicit_path_tests`: где в команде поиска путь, а где образец.

use ci_guard::places::has_explicit_path;

#[test]
fn absolute_path_is_seen_with_and_without_quotes() {
    for cmd in [
        "ls -la /srv/other",
        "ls -la \"/srv/other\"",
        "ls -la '/srv/other dir'",
        "ls \"/другая/папка\"",
        "ls ~/x",
        "ls \"c:/other\"",
        "find \"/srv/other dir\" -name x",
        "get-childitem -path \"/srv/other\"",
        "rg --files \"/srv/other\"",
        "find -L \"/srv/other\"",
        "find -H /srv/other -name x",
        "find -E /srv/other -regex \".*(a|b)\"",
        "find -dsx /srv/other",
        "find -X -f /srv/other -name x",
        "find -O3 /srv/other -name x",
        "find -D tree -L /srv/other -name x",
        "find -- /srv/other",
    ] {
        assert!(has_explicit_path(cmd), "{cmd}");
    }
    for cmd in ["ls", "ls src/a", "ls \"src/a\"", "grep -rn \"a/b\" ."] {
        assert!(!has_explicit_path(cmd), "{cmd}");
    }
}

/// Образец поиска, похожий на путь, запрет не снимает; настоящий путь рядом
/// с ним виден.
#[test]
fn search_pattern_is_not_a_path() {
    for cmd in [
        "grep -rn \"//TODO\" .",
        "grep -rn \"/api/orders\" src",
        "grep -A 3 '//TODO' .",
        "grep -e \"//TODO\" -e \"//FIXME\" .",
        "rg \"//*\"",
        "rg -g \"*.rs\" \"//TODO\"",
        "rg -r \"x\" \"//TODO\"",
        "select-string -pattern \"//TODO\" -path *.bsl",
        "sls \"//TODO\" *.bsl",
        "sls \"todo\", \"//TODO\" *.bsl",
        "findstr \"//TODO\" *.bsl",
        "find . -path \"/src/*\"",
        "find . -path /src -prune",
        "find -D tree . -path \"/src/*\"",
        "find -O3 -L src -path \"/src/*\"",
        "find src /( -name a -o -name b /)",
        "grep -rn /api src",
        "grep -rn /api/orders",
        "grep -c /api src",
        "grep -rnF /api src",
        "grep -Ern /api src",
        "grep -EHn /api src",
        "grep -rn -e /api src",
        "grep -e/api src",
        "grep -rnA 3 /api src",
        "grep -rnA3 /api src",
        "grep -rn --color /api src",
        "grep -rn --include \"*.rs\" /api src",
        "grep -rn --regexp=/api src",
        "grep -rn -- /api src",
        "rg -t rust /api src",
        "grep -rnEC3 /api src",
        "grep -rnFe /api src",
        "grep \"/api\" -rnE src",
        "grep --binary-files text /api src",
        "grep --label x /api src",
        "rg --color never /api src",
        "rg --color never \"//TODO\" src",
        "rg --colors match:none /api src",
        "rg --engine pcre2 /api src",
        "rg --pre cat /api src",
        "rg --type-add \"x:*.x\" /api src",
        "rg --context-separator x /api src",
        "rg --field-match-separator x /api src",
        "rg -E utf8 /api src",
        "rg -Fg \"*.rs\" /api src",
    ] {
        assert!(!has_explicit_path(cmd), "{cmd}");
    }
    for cmd in [
        "grep -rn \"//TODO\" /другая/папка",
        "grep -rn \"//TODO\" \"/другая/папка\"",
        "rg 'todo' '/srv/other'",
        "select-string -pattern \"//TODO\" -path \"/srv/other\"",
        "grep -e foo \"/etc/hosts\"",
        "grep -efoo /etc/hosts",
        "grep --regexp=foo \"/etc/hosts\"",
        "grep \"/etc/hosts\" -e foo",
        "grep -rn /api /etc/nginx",
        "grep -c foo /etc/hosts",
        "grep -c \"\" /etc/hosts",
        "grep -E -n foo /etc/hosts",
        "grep -rnE foo /etc/hosts",
        "grep -c 3 /etc/hosts",
        "grep -rn -e \"-x\" /srv/other",
        "grep foo -rnE /srv/other",
        "grep --color foo /etc/hosts",
        "rg -uu foo /srv/other",
        "rg -g \"*.rs\" foo \"/srv/other\"",
        "rg --color never foo /srv/other",
        "rg -E utf8 foo /srv/other",
        "rg -F foo /srv/other",
    ] {
        assert!(has_explicit_path(cmd), "{cmd}");
    }
}
