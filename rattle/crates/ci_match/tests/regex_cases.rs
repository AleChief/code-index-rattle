//! Совпадения и тексты ошибок, сверенные с крейтом `regex` 1.13.1.
//! Таблицы построены программой, ожидания в них — ответы настоящего крейта.

use ci_match::{Regex, Searcher};

/// Шаблон, режимы (`m`, `i`), текст, все совпадения подряд.
type Case = (
    &'static str,
    &'static str,
    &'static str,
    &'static [(usize, usize)],
);

/// Все совпадения подряд, как у `find_iter`: пустое впритык к прошлому пропускается.
fn find_all(
    regex: &Regex,
    searcher: &mut Searcher,
    reuse: bool,
    text: &str,
) -> Vec<(usize, usize)> {
    let mut found: Vec<(usize, usize)> = Vec::new();
    let mut at = 0;
    while at <= text.len() {
        let next = if reuse {
            searcher.find_at(text, at)
        } else {
            regex.find_at(text, at)
        };
        let Some((start, end)) = next else { break };
        let touches = !found.is_empty() && found[found.len() - 1].1 == start;
        if start == end && touches {
            at = end + 1;
            while at < text.len() && !text.is_char_boundary(at) {
                at += 1;
            }
            continue;
        }
        found.push((start, end));
        at = end;
    }
    found
}

fn check(cases: &[Case]) {
    // на длинном тексте поисковик строит таблицу ДКА и дальше пользуется ею всегда
    let long = "\n".repeat(300);
    for &(pattern, mode, text, expected) in cases {
        let regex = match Regex::with_options(pattern, mode.contains('m'), mode.contains('i')) {
            Ok(regex) => regex,
            Err(error) => panic!("{pattern:?}: {error}"),
        };
        let mut searcher = regex.searcher();
        searcher.is_match(long.as_str());
        for reuse in [false, true] {
            let found = find_all(&regex, &mut searcher, reuse, text);
            assert_eq!(
                found.as_slice(),
                expected,
                "{pattern:?} {mode:?} на {text:?}, память общая: {reuse}"
            );
        }
        assert_eq!(
            regex.is_match(text),
            !expected.is_empty(),
            "{pattern:?} на {text:?}"
        );
        assert_eq!(
            searcher.is_match(text),
            !expected.is_empty(),
            "{pattern:?} на {text:?}"
        );
    }
}

#[test]
fn testdata() {
    check(TESTDATA);
}

#[test]
fn own() {
    check(OWN);
}

#[test]
fn random() {
    check(RANDOM);
}

#[test]
fn unsupported() {
    for &pattern in UNSUPPORTED {
        match Regex::new(pattern) {
            Ok(_) => panic!("{pattern:?} принят"),
            Err(error) => assert!(
                error.contains("property not found (supported:"),
                "{pattern:?}: {error}"
            ),
        }
    }
}

#[test]
fn errors() {
    for &(pattern, expected) in ERRORS {
        match Regex::new(pattern) {
            Ok(_) => panic!("{pattern:?} принят"),
            Err(error) => assert_eq!(error, expected, "{pattern:?}"),
        }
    }
}

/// Проверки из `testdata` крейта regex 1.13.1 (MIT/Apache-2.0).
const TESTDATA: &[Case] = &[
    // crazy/ranges
    (
        "(?-u)\\b(?:[0-9]|[1-9][0-9]|1[0-9][0-9]|2[0-4][0-9]|25[0-5])\\b",
        "",
        "num: 255",
        &[(5, 8)],
    ),
    // crazy/ranges-not
    (
        "(?-u)\\b(?:[0-9]|[1-9][0-9]|1[0-9][0-9]|2[0-4][0-9]|25[0-5])\\b",
        "",
        "num: 256",
        &[],
    ),
    // crazy/float1
    ("[-+]?[0-9]*\\.?[0-9]+", "", "0.1", &[(0, 3)]),
    // crazy/float3
    ("[-+]?[0-9]*\\.?[0-9]+", "", "a1.2", &[(1, 4)]),
    // crazy/float4
    ("[-+]?[0-9]*\\.?[0-9]+", "", "1.a", &[(0, 1)]),
    // crazy/float5
    ("^[-+]?[0-9]*\\.?[0-9]+$", "", "1.a", &[]),
    // crazy/email
    (
        "(?i-u)\\b[A-Z0-9._%+-]+@[A-Z0-9.-]+\\.[A-Z]{2,4}\\b",
        "",
        "mine is jam.slam@gmail.com ",
        &[(8, 26)],
    ),
    // crazy/email-not
    (
        "(?i-u)\\b[A-Z0-9._%+-]+@[A-Z0-9.-]+\\.[A-Z]{2,4}\\b",
        "",
        "mine is jam.slam@gmail ",
        &[],
    ),
    // crazy/email-big
    (
        "[a-z0-9!#$%&'*+/=?^_`{|}~-]+(?:\\.[a-z0-9!#$%&'*+/=?^_`{|}~-]+)*@(?:[a-z0-9](?:[a-z0-9-]*[a-z0-9])?\\.)+[a-z0-9](?:[a-z0-9-]*[a-z0-9])?",
        "",
        "mine is jam.slam@gmail.com ",
        &[(8, 26)],
    ),
    // crazy/start-end-empty
    ("^$", "", "", &[(0, 0)]),
    // crazy/start-end-empty-rev
    ("$^", "", "", &[(0, 0)]),
    // crazy/start-end-empty-many-1
    ("^$^$^$", "", "", &[(0, 0)]),
    // crazy/start-end-empty-many-2
    ("^^^$$$", "", "", &[(0, 0)]),
    // crazy/start-end-empty-rep
    (
        "(?:^$)*",
        "",
        "a\nb\nc",
        &[(0, 0), (1, 1), (2, 2), (3, 3), (4, 4), (5, 5)],
    ),
    // crazy/start-end-empty-rep-rev
    (
        "(?:$^)*",
        "",
        "a\nb\nc",
        &[(0, 0), (1, 1), (2, 2), (3, 3), (4, 4), (5, 5)],
    ),
    // crazy/neg-class-letter
    ("[^ac]", "", "acx", &[(2, 3)]),
    // crazy/neg-class-letter-comma
    ("[^a,]", "", "a,x", &[(2, 3)]),
    // crazy/neg-class-letter-space
    ("[^a[:space:]]", "", "a x", &[(2, 3)]),
    // crazy/neg-class-comma
    ("[^,]", "", ",,x", &[(2, 3)]),
    // crazy/neg-class-space
    ("[^[:space:]]", "", " a", &[(1, 2)]),
    // crazy/neg-class-space-comma
    ("[^,[:space:]]", "", ", a", &[(2, 3)]),
    // crazy/neg-class-comma-space
    ("[^[:space:],]", "", " ,a", &[(2, 3)]),
    // crazy/neg-class-ascii
    ("[^[:alpha:]Z]", "", "A1", &[(1, 2)]),
    // crazy/lazy-many-many
    ("(?:(?:.*)*?)=", "", "a=b", &[(0, 2)]),
    // crazy/lazy-many-optional
    ("(?:(?:.?)*?)=", "", "a=b", &[(0, 2)]),
    // crazy/lazy-one-many-many
    ("(?:(?:.*)+?)=", "", "a=b", &[(0, 2)]),
    // crazy/lazy-one-many-optional
    ("(?:(?:.?)+?)=", "", "a=b", &[(0, 2)]),
    // crazy/lazy-range-min-many
    ("(?:(?:.*){1,}?)=", "", "a=b", &[(0, 2)]),
    // crazy/lazy-range-many
    ("(?:(?:.*){1,2}?)=", "", "a=b", &[(0, 2)]),
    // crazy/greedy-many-many
    ("(?:(?:.*)*)=", "", "a=b", &[(0, 2)]),
    // crazy/greedy-many-optional
    ("(?:(?:.?)*)=", "", "a=b", &[(0, 2)]),
    // crazy/greedy-one-many-many
    ("(?:(?:.*)+)=", "", "a=b", &[(0, 2)]),
    // crazy/greedy-one-many-optional
    ("(?:(?:.?)+)=", "", "a=b", &[(0, 2)]),
    // crazy/greedy-range-min-many
    ("(?:(?:.*){1,})=", "", "a=b", &[(0, 2)]),
    // crazy/greedy-range-many
    ("(?:(?:.*){1,2})=", "", "a=b", &[(0, 2)]),
    // crazy/empty1
    ("", "", "", &[(0, 0)]),
    // crazy/empty2
    ("", "", "abc", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // crazy/empty3
    ("(?:)", "", "abc", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // crazy/empty4
    ("(?:)*", "", "abc", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // crazy/empty5
    ("(?:)+", "", "abc", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // crazy/empty6
    ("(?:)?", "", "abc", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // crazy/empty7
    ("(?:)(?:)", "", "abc", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // crazy/empty8
    ("(?:)+|z", "", "abc", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // crazy/empty9
    ("z|(?:)+", "", "abc", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // crazy/empty10
    ("(?:)+|b", "", "abc", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // crazy/empty11
    ("b|(?:)+", "", "abc", &[(0, 0), (1, 2), (3, 3)]),
    // crlf/basic
    (
        "(?mR)^[a-z]+$",
        "",
        "abc\r\ndef\r\nxyz",
        &[(0, 3), (5, 8), (10, 13)],
    ),
    // crlf/start-end-non-empty
    ("(?mR)^$", "", "abc\r\ndef\r\nxyz", &[]),
    // crlf/start-end-empty
    ("(?mR)^$", "", "", &[(0, 0)]),
    // crlf/start-end-before-after
    ("(?mR)^$", "", "\r\n", &[(0, 0), (2, 2)]),
    // crlf/start-no-split
    (
        "(?mR)^",
        "",
        "abc\r\ndef\r\nxyz",
        &[(0, 0), (5, 5), (10, 10)],
    ),
    // crlf/start-no-split-adjacent
    (
        "(?mR)^",
        "",
        "\r\n\r\n\r\n",
        &[(0, 0), (2, 2), (4, 4), (6, 6)],
    ),
    // crlf/start-no-split-adjacent-cr
    ("(?mR)^", "", "\r\r\r", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // crlf/start-no-split-adjacent-lf
    ("(?mR)^", "", "\n\n\n", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // crlf/end-no-split
    (
        "(?mR)$",
        "",
        "abc\r\ndef\r\nxyz",
        &[(3, 3), (8, 8), (13, 13)],
    ),
    // crlf/end-no-split-adjacent
    (
        "(?mR)$",
        "",
        "\r\n\r\n\r\n",
        &[(0, 0), (2, 2), (4, 4), (6, 6)],
    ),
    // crlf/end-no-split-adjacent-cr
    ("(?mR)$", "", "\r\r\r", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // crlf/end-no-split-adjacent-lf
    ("(?mR)$", "", "\n\n\n", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // crlf/dot-no-crlf
    ("(?R).", "", "\r\n\r\n\r\n", &[]),
    // crlf/onepass-wrong-crlf-with-capture
    ("(?Rm:().$)", "", "ZZ\r", &[(1, 2)]),
    // empty/100
    ("|b", "", "abc", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // empty/110
    ("b|", "", "abc", &[(0, 0), (1, 2), (3, 3)]),
    // empty/120
    ("|z", "", "abc", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // empty/130
    ("z|", "", "abc", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // empty/200
    ("|", "", "abc", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // empty/210
    ("||", "", "abc", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // empty/220
    ("||b", "", "abc", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // empty/230
    ("b||", "", "abc", &[(0, 0), (1, 2), (3, 3)]),
    // empty/240
    ("||z", "", "abc", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // empty/300
    ("(?:)|b", "", "abc", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // empty/310
    ("b|(?:)", "", "abc", &[(0, 0), (1, 2), (3, 3)]),
    // empty/320
    ("(?:|)", "", "abc", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // empty/330
    ("(?:|)|z", "", "abc", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // empty/400
    ("a(?:)|b", "", "abc", &[(0, 1), (1, 2)]),
    // empty/500
    ("", "", "", &[(0, 0)]),
    // empty/510
    ("", "", "a", &[(0, 0), (1, 1)]),
    // empty/520
    ("", "", "abc", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // empty/600
    ("(?:|a)*", "", "aaa", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // empty/610
    ("(?:|a)+", "", "aaa", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // expensive/regression-many-repeat-no-stack-overflow
    ("^.{1,2500}", "", "a", &[(0, 1)]),
    // expensive/backtrack-blow-visited-capacity
    (
        "\\pL{50}",
        "",
        "abcdefghijklmnopqrstuvwxyabcdefghijklmnopqrstuvwxyabcdefghijklmnopqrstuvwxyabcdefghijklmnopqrstuvwxyabcdefghijklmnopqrstuvwxyabcdefghijklmnopqrstuvwxyZZ",
        &[(0, 50), (50, 100), (100, 150)],
    ),
    // flags/1
    ("(?i)abc", "", "ABC", &[(0, 3)]),
    // flags/2
    ("(?i)a(?-i)bc", "", "Abc", &[(0, 3)]),
    // flags/3
    ("(?i)a(?-i)bc", "", "ABC", &[]),
    // flags/4
    ("(?is)a.", "", "A\n", &[(0, 2)]),
    // flags/5
    ("(?is)a.(?-is)a.", "", "A\nab", &[(0, 4)]),
    // flags/6
    ("(?is)a.(?-is)a.", "", "A\na\n", &[]),
    // flags/9
    ("(?U)a+?", "", "aa", &[(0, 2)]),
    // flags/10
    ("(?U)(?-U)a+", "", "aa", &[(0, 2)]),
    // iter/1
    ("a", "", "aaa", &[(0, 1), (1, 2), (2, 3)]),
    // iter/2
    ("a", "", "aba", &[(0, 1), (2, 3)]),
    // iter/empty1
    ("", "", "", &[(0, 0)]),
    // iter/empty2
    ("", "", "abc", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // iter/empty3
    ("(?:)", "", "abc", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // iter/empty4
    ("(?:)*", "", "abc", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // iter/empty5
    ("(?:)+", "", "abc", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // iter/empty6
    ("(?:)?", "", "abc", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // iter/empty7
    ("(?:)(?:)", "", "abc", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // iter/empty8
    ("(?:)+|z", "", "abc", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // iter/empty9
    ("z|(?:)+", "", "abc", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // iter/empty10
    ("(?:)+|b", "", "abc", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // iter/empty11
    ("b|(?:)+", "", "abc", &[(0, 0), (1, 2), (3, 3)]),
    // iter/start1
    ("^a", "", "a", &[(0, 1)]),
    // iter/start2
    ("^a", "", "aa", &[(0, 1)]),
    // iter/nonempty-followedby-empty
    ("abc|.*?", "", "abczzz", &[(0, 3), (4, 4), (5, 5), (6, 6)]),
    // iter/nonempty-followedby-oneempty
    ("abc|.*?", "", "abcz", &[(0, 3), (4, 4)]),
    // iter/nonempty-followedby-onemixed
    ("abc|.*?", "", "abczabc", &[(0, 3), (4, 7)]),
    // iter/nonempty-followedby-twomixed
    ("abc|.*?", "", "abczzabc", &[(0, 3), (4, 4), (5, 8)]),
    // misc/ascii-literal
    ("a", "", "a", &[(0, 1)]),
    // misc/ascii-literal-not
    ("a", "", "z", &[]),
    // misc/anchor-start-end-line
    ("(?m)^bar$", "", "foo\nbar\nbaz", &[(4, 7)]),
    // misc/prefix-literal-match
    ("^abc", "", "abc", &[(0, 3)]),
    // misc/prefix-literal-no-match
    ("^abc", "", "zabc", &[]),
    // misc/one-literal-edge
    ("abc", "", "xxxxxab", &[]),
    // misc/terminates
    ("a$", "", "a", &[(0, 1)]),
    // misc/suffix-100
    (".*abcd", "", "abcd", &[(0, 4)]),
    // misc/suffix-200
    (".*(?:abcd)+", "", "abcd", &[(0, 4)]),
    // misc/suffix-300
    (".*(?:abcd)+", "", "abcdabcd", &[(0, 8)]),
    // misc/suffix-400
    (".*(?:abcd)+", "", "abcdxabcd", &[(0, 9)]),
    // misc/suffix-500
    (".*x(?:abcd)+", "", "abcdxabcd", &[(0, 9)]),
    // misc/suffix-600
    ("[^abcd]*x(?:abcd)+", "", "abcdxabcd", &[(4, 9)]),
    // multiline/basic1
    (
        "(?m)^[a-z]+$",
        "",
        "abc\ndef\nxyz",
        &[(0, 3), (4, 7), (8, 11)],
    ),
    // multiline/basic1-crlf
    (
        "(?Rm)^[a-z]+$",
        "",
        "abc\ndef\nxyz",
        &[(0, 3), (4, 7), (8, 11)],
    ),
    // multiline/basic1-crlf-cr
    (
        "(?Rm)^[a-z]+$",
        "",
        "abc\rdef\rxyz",
        &[(0, 3), (4, 7), (8, 11)],
    ),
    // multiline/basic2
    ("(?m)^$", "", "abc\ndef\nxyz", &[]),
    // multiline/basic2-crlf
    ("(?Rm)^$", "", "abc\ndef\nxyz", &[]),
    // multiline/basic2-crlf-cr
    ("(?Rm)^$", "", "abc\rdef\rxyz", &[]),
    // multiline/basic3
    ("(?m)^", "", "abc\ndef\nxyz", &[(0, 0), (4, 4), (8, 8)]),
    // multiline/basic3-crlf
    ("(?Rm)^", "", "abc\ndef\nxyz", &[(0, 0), (4, 4), (8, 8)]),
    // multiline/basic3-crlf-cr
    ("(?Rm)^", "", "abc\rdef\rxyz", &[(0, 0), (4, 4), (8, 8)]),
    // multiline/basic4
    ("(?m)$", "", "abc\ndef\nxyz", &[(3, 3), (7, 7), (11, 11)]),
    // multiline/basic4-crlf
    ("(?Rm)$", "", "abc\ndef\nxyz", &[(3, 3), (7, 7), (11, 11)]),
    // multiline/basic4-crlf-cr
    ("(?Rm)$", "", "abc\rdef\rxyz", &[(3, 3), (7, 7), (11, 11)]),
    // multiline/basic5
    ("(?m)^[a-z]", "", "abc\ndef\nxyz", &[(0, 1), (4, 5), (8, 9)]),
    // multiline/basic5-crlf
    (
        "(?Rm)^[a-z]",
        "",
        "abc\ndef\nxyz",
        &[(0, 1), (4, 5), (8, 9)],
    ),
    // multiline/basic5-crlf-cr
    (
        "(?Rm)^[a-z]",
        "",
        "abc\rdef\rxyz",
        &[(0, 1), (4, 5), (8, 9)],
    ),
    // multiline/basic6
    ("(?m)[a-z]^", "", "abc\ndef\nxyz", &[]),
    // multiline/basic6-crlf
    ("(?Rm)[a-z]^", "", "abc\ndef\nxyz", &[]),
    // multiline/basic6-crlf-cr
    ("(?Rm)[a-z]^", "", "abc\rdef\rxyz", &[]),
    // multiline/basic7
    (
        "(?m)[a-z]$",
        "",
        "abc\ndef\nxyz",
        &[(2, 3), (6, 7), (10, 11)],
    ),
    // multiline/basic7-crlf
    (
        "(?Rm)[a-z]$",
        "",
        "abc\ndef\nxyz",
        &[(2, 3), (6, 7), (10, 11)],
    ),
    // multiline/basic7-crlf-cr
    (
        "(?Rm)[a-z]$",
        "",
        "abc\rdef\rxyz",
        &[(2, 3), (6, 7), (10, 11)],
    ),
    // multiline/basic8
    ("(?m)$[a-z]", "", "abc\ndef\nxyz", &[]),
    // multiline/basic8-crlf
    ("(?Rm)$[a-z]", "", "abc\ndef\nxyz", &[]),
    // multiline/basic8-crlf-cr
    ("(?Rm)$[a-z]", "", "abc\rdef\rxyz", &[]),
    // multiline/basic9
    ("(?m)^$", "", "", &[(0, 0)]),
    // multiline/basic9-crlf
    ("(?Rm)^$", "", "", &[(0, 0)]),
    // multiline/repeat1
    (
        "(?m)(?:^$)*",
        "",
        "a\nb\nc",
        &[(0, 0), (1, 1), (2, 2), (3, 3), (4, 4), (5, 5)],
    ),
    // multiline/repeat1-crlf
    (
        "(?Rm)(?:^$)*",
        "",
        "a\nb\nc",
        &[(0, 0), (1, 1), (2, 2), (3, 3), (4, 4), (5, 5)],
    ),
    // multiline/repeat1-crlf-cr
    (
        "(?Rm)(?:^$)*",
        "",
        "a\rb\rc",
        &[(0, 0), (1, 1), (2, 2), (3, 3), (4, 4), (5, 5)],
    ),
    // multiline/repeat1-no-multi
    (
        "(?:^$)*",
        "",
        "a\nb\nc",
        &[(0, 0), (1, 1), (2, 2), (3, 3), (4, 4), (5, 5)],
    ),
    // multiline/repeat1-no-multi-crlf
    (
        "(?R)(?:^$)*",
        "",
        "a\nb\nc",
        &[(0, 0), (1, 1), (2, 2), (3, 3), (4, 4), (5, 5)],
    ),
    // multiline/repeat1-no-multi-crlf-cr
    (
        "(?R)(?:^$)*",
        "",
        "a\rb\rc",
        &[(0, 0), (1, 1), (2, 2), (3, 3), (4, 4), (5, 5)],
    ),
    // multiline/repeat2
    (
        "(?m)(?:^|a)+",
        "",
        "a\naaa\n",
        &[(0, 0), (2, 2), (3, 5), (6, 6)],
    ),
    // multiline/repeat2-crlf
    (
        "(?Rm)(?:^|a)+",
        "",
        "a\naaa\n",
        &[(0, 0), (2, 2), (3, 5), (6, 6)],
    ),
    // multiline/repeat2-crlf-cr
    (
        "(?Rm)(?:^|a)+",
        "",
        "a\raaa\r",
        &[(0, 0), (2, 2), (3, 5), (6, 6)],
    ),
    // multiline/repeat2-no-multi
    ("(?:^|a)+", "", "a\naaa\n", &[(0, 0), (2, 5)]),
    // multiline/repeat2-no-multi-crlf
    ("(?R)(?:^|a)+", "", "a\naaa\n", &[(0, 0), (2, 5)]),
    // multiline/repeat2-no-multi-crlf-cr
    ("(?R)(?:^|a)+", "", "a\raaa\r", &[(0, 0), (2, 5)]),
    // multiline/repeat3
    (
        "(?m)(?:^|a)*",
        "",
        "a\naaa\n",
        &[(0, 0), (1, 1), (2, 2), (3, 5), (6, 6)],
    ),
    // multiline/repeat3-crlf
    (
        "(?Rm)(?:^|a)*",
        "",
        "a\naaa\n",
        &[(0, 0), (1, 1), (2, 2), (3, 5), (6, 6)],
    ),
    // multiline/repeat3-crlf-cr
    (
        "(?Rm)(?:^|a)*",
        "",
        "a\raaa\r",
        &[(0, 0), (1, 1), (2, 2), (3, 5), (6, 6)],
    ),
    // multiline/repeat3-no-multi
    (
        "(?:^|a)*",
        "",
        "a\naaa\n",
        &[(0, 0), (1, 1), (2, 5), (6, 6)],
    ),
    // multiline/repeat3-no-multi-crlf
    (
        "(?R)(?:^|a)*",
        "",
        "a\naaa\n",
        &[(0, 0), (1, 1), (2, 5), (6, 6)],
    ),
    // multiline/repeat3-no-multi-crlf-cr
    (
        "(?R)(?:^|a)*",
        "",
        "a\raaa\r",
        &[(0, 0), (1, 1), (2, 5), (6, 6)],
    ),
    // multiline/repeat4
    (
        "(?m)(?:^|a+)",
        "",
        "a\naaa\n",
        &[(0, 0), (2, 2), (3, 5), (6, 6)],
    ),
    // multiline/repeat4-crlf
    (
        "(?Rm)(?:^|a+)",
        "",
        "a\naaa\n",
        &[(0, 0), (2, 2), (3, 5), (6, 6)],
    ),
    // multiline/repeat4-crlf-cr
    (
        "(?Rm)(?:^|a+)",
        "",
        "a\raaa\r",
        &[(0, 0), (2, 2), (3, 5), (6, 6)],
    ),
    // multiline/repeat4-no-multi
    ("(?:^|a+)", "", "a\naaa\n", &[(0, 0), (2, 5)]),
    // multiline/repeat4-no-multi-crlf
    ("(?R)(?:^|a+)", "", "a\naaa\n", &[(0, 0), (2, 5)]),
    // multiline/repeat4-no-multi-crlf-cr
    ("(?R)(?:^|a+)", "", "a\raaa\r", &[(0, 0), (2, 5)]),
    // multiline/repeat5
    (
        "(?m)(?:^|a*)",
        "",
        "a\naaa\n",
        &[(0, 0), (1, 1), (2, 2), (3, 5), (6, 6)],
    ),
    // multiline/repeat5-crlf
    (
        "(?Rm)(?:^|a*)",
        "",
        "a\naaa\n",
        &[(0, 0), (1, 1), (2, 2), (3, 5), (6, 6)],
    ),
    // multiline/repeat5-crlf-cr
    (
        "(?Rm)(?:^|a*)",
        "",
        "a\raaa\r",
        &[(0, 0), (1, 1), (2, 2), (3, 5), (6, 6)],
    ),
    // multiline/repeat5-no-multi
    (
        "(?:^|a*)",
        "",
        "a\naaa\n",
        &[(0, 0), (1, 1), (2, 5), (6, 6)],
    ),
    // multiline/repeat5-no-multi-crlf
    (
        "(?R)(?:^|a*)",
        "",
        "a\naaa\n",
        &[(0, 0), (1, 1), (2, 5), (6, 6)],
    ),
    // multiline/repeat5-no-multi-crlf-cr
    (
        "(?R)(?:^|a*)",
        "",
        "a\raaa\r",
        &[(0, 0), (1, 1), (2, 5), (6, 6)],
    ),
    // multiline/repeat6
    (
        "(?m)(?:^[a-z])+",
        "",
        "abc\ndef\nxyz",
        &[(0, 1), (4, 5), (8, 9)],
    ),
    // multiline/repeat6-crlf
    (
        "(?Rm)(?:^[a-z])+",
        "",
        "abc\ndef\nxyz",
        &[(0, 1), (4, 5), (8, 9)],
    ),
    // multiline/repeat6-crlf-cr
    (
        "(?Rm)(?:^[a-z])+",
        "",
        "abc\rdef\rxyz",
        &[(0, 1), (4, 5), (8, 9)],
    ),
    // multiline/repeat6-no-multi
    ("(?:^[a-z])+", "", "abc\ndef\nxyz", &[(0, 1)]),
    // multiline/repeat6-no-multi-crlf
    ("(?R)(?:^[a-z])+", "", "abc\ndef\nxyz", &[(0, 1)]),
    // multiline/repeat6-no-multi-crlf-cr
    ("(?R)(?:^[a-z])+", "", "abc\rdef\rxyz", &[(0, 1)]),
    // multiline/repeat7
    ("(?m)(?:^[a-z]{3}\\n?)+", "", "abc\ndef\nxyz", &[(0, 11)]),
    // multiline/repeat7-crlf
    ("(?Rm)(?:^[a-z]{3}\\n?)+", "", "abc\ndef\nxyz", &[(0, 11)]),
    // multiline/repeat7-crlf-cr
    ("(?Rm)(?:^[a-z]{3}\\r?)+", "", "abc\rdef\rxyz", &[(0, 11)]),
    // multiline/repeat7-no-multi
    ("(?:^[a-z]{3}\\n?)+", "", "abc\ndef\nxyz", &[(0, 4)]),
    // multiline/repeat7-no-multi-crlf
    ("(?R)(?:^[a-z]{3}\\n?)+", "", "abc\ndef\nxyz", &[(0, 4)]),
    // multiline/repeat7-no-multi-crlf-cr
    ("(?R)(?:^[a-z]{3}\\r?)+", "", "abc\rdef\rxyz", &[(0, 4)]),
    // multiline/repeat8
    ("(?m)(?:^[a-z]{3}\\n?)*", "", "abc\ndef\nxyz", &[(0, 11)]),
    // multiline/repeat8-crlf
    ("(?Rm)(?:^[a-z]{3}\\n?)*", "", "abc\ndef\nxyz", &[(0, 11)]),
    // multiline/repeat8-crlf-cr
    ("(?Rm)(?:^[a-z]{3}\\r?)*", "", "abc\rdef\rxyz", &[(0, 11)]),
    // multiline/repeat8-no-multi
    (
        "(?:^[a-z]{3}\\n?)*",
        "",
        "abc\ndef\nxyz",
        &[
            (0, 4),
            (5, 5),
            (6, 6),
            (7, 7),
            (8, 8),
            (9, 9),
            (10, 10),
            (11, 11),
        ],
    ),
    // multiline/repeat8-no-multi-crlf
    (
        "(?R)(?:^[a-z]{3}\\n?)*",
        "",
        "abc\ndef\nxyz",
        &[
            (0, 4),
            (5, 5),
            (6, 6),
            (7, 7),
            (8, 8),
            (9, 9),
            (10, 10),
            (11, 11),
        ],
    ),
    // multiline/repeat8-no-multi-crlf-cr
    (
        "(?R)(?:^[a-z]{3}\\r?)*",
        "",
        "abc\rdef\rxyz",
        &[
            (0, 4),
            (5, 5),
            (6, 6),
            (7, 7),
            (8, 8),
            (9, 9),
            (10, 10),
            (11, 11),
        ],
    ),
    // multiline/repeat9
    ("(?m)(?:\\n?[a-z]{3}$)+", "", "abc\ndef\nxyz", &[(0, 11)]),
    // multiline/repeat9-crlf
    ("(?Rm)(?:\\n?[a-z]{3}$)+", "", "abc\ndef\nxyz", &[(0, 11)]),
    // multiline/repeat9-crlf-cr
    ("(?Rm)(?:\\r?[a-z]{3}$)+", "", "abc\rdef\rxyz", &[(0, 11)]),
    // multiline/repeat9-no-multi
    ("(?:\\n?[a-z]{3}$)+", "", "abc\ndef\nxyz", &[(7, 11)]),
    // multiline/repeat9-no-multi-crlf
    ("(?R)(?:\\n?[a-z]{3}$)+", "", "abc\ndef\nxyz", &[(7, 11)]),
    // multiline/repeat9-no-multi-crlf-cr
    ("(?R)(?:\\r?[a-z]{3}$)+", "", "abc\rdef\rxyz", &[(7, 11)]),
    // multiline/repeat10
    ("(?m)(?:\\n?[a-z]{3}$)*", "", "abc\ndef\nxyz", &[(0, 11)]),
    // multiline/repeat10-crlf
    ("(?Rm)(?:\\n?[a-z]{3}$)*", "", "abc\ndef\nxyz", &[(0, 11)]),
    // multiline/repeat10-crlf-cr
    ("(?Rm)(?:\\r?[a-z]{3}$)*", "", "abc\rdef\rxyz", &[(0, 11)]),
    // multiline/repeat10-no-multi
    (
        "(?:\\n?[a-z]{3}$)*",
        "",
        "abc\ndef\nxyz",
        &[
            (0, 0),
            (1, 1),
            (2, 2),
            (3, 3),
            (4, 4),
            (5, 5),
            (6, 6),
            (7, 11),
        ],
    ),
    // multiline/repeat10-no-multi-crlf
    (
        "(?R)(?:\\n?[a-z]{3}$)*",
        "",
        "abc\ndef\nxyz",
        &[
            (0, 0),
            (1, 1),
            (2, 2),
            (3, 3),
            (4, 4),
            (5, 5),
            (6, 6),
            (7, 11),
        ],
    ),
    // multiline/repeat10-no-multi-crlf-cr
    (
        "(?R)(?:\\r?[a-z]{3}$)*",
        "",
        "abc\rdef\rxyz",
        &[
            (0, 0),
            (1, 1),
            (2, 2),
            (3, 3),
            (4, 4),
            (5, 5),
            (6, 6),
            (7, 11),
        ],
    ),
    // multiline/repeat11
    (
        "(?m)^*",
        "",
        "\naa\n",
        &[(0, 0), (1, 1), (2, 2), (3, 3), (4, 4)],
    ),
    // multiline/repeat11-crlf
    (
        "(?Rm)^*",
        "",
        "\naa\n",
        &[(0, 0), (1, 1), (2, 2), (3, 3), (4, 4)],
    ),
    // multiline/repeat11-crlf-cr
    (
        "(?Rm)^*",
        "",
        "\raa\r",
        &[(0, 0), (1, 1), (2, 2), (3, 3), (4, 4)],
    ),
    // multiline/repeat11-no-multi
    (
        "^*",
        "",
        "\naa\n",
        &[(0, 0), (1, 1), (2, 2), (3, 3), (4, 4)],
    ),
    // multiline/repeat11-no-multi-crlf
    (
        "(?R)^*",
        "",
        "\naa\n",
        &[(0, 0), (1, 1), (2, 2), (3, 3), (4, 4)],
    ),
    // multiline/repeat11-no-multi-crlf-cr
    (
        "(?R)^*",
        "",
        "\raa\r",
        &[(0, 0), (1, 1), (2, 2), (3, 3), (4, 4)],
    ),
    // multiline/repeat12
    ("(?m)^+", "", "\naa\n", &[(0, 0), (1, 1), (4, 4)]),
    // multiline/repeat12-crlf
    ("(?Rm)^+", "", "\naa\n", &[(0, 0), (1, 1), (4, 4)]),
    // multiline/repeat12-crlf-cr
    ("(?Rm)^+", "", "\raa\r", &[(0, 0), (1, 1), (4, 4)]),
    // multiline/repeat12-no-multi
    ("^+", "", "\naa\n", &[(0, 0)]),
    // multiline/repeat12-no-multi-crlf
    ("(?R)^+", "", "\naa\n", &[(0, 0)]),
    // multiline/repeat12-no-multi-crlf-cr
    ("(?R)^+", "", "\raa\r", &[(0, 0)]),
    // multiline/repeat13
    (
        "(?m)$*",
        "",
        "\naa\n",
        &[(0, 0), (1, 1), (2, 2), (3, 3), (4, 4)],
    ),
    // multiline/repeat13-crlf
    (
        "(?Rm)$*",
        "",
        "\naa\n",
        &[(0, 0), (1, 1), (2, 2), (3, 3), (4, 4)],
    ),
    // multiline/repeat13-crlf-cr
    (
        "(?Rm)$*",
        "",
        "\raa\r",
        &[(0, 0), (1, 1), (2, 2), (3, 3), (4, 4)],
    ),
    // multiline/repeat13-no-multi
    (
        "$*",
        "",
        "\naa\n",
        &[(0, 0), (1, 1), (2, 2), (3, 3), (4, 4)],
    ),
    // multiline/repeat13-no-multi-crlf
    (
        "(?R)$*",
        "",
        "\naa\n",
        &[(0, 0), (1, 1), (2, 2), (3, 3), (4, 4)],
    ),
    // multiline/repeat13-no-multi-crlf-cr
    (
        "(?R)$*",
        "",
        "\raa\r",
        &[(0, 0), (1, 1), (2, 2), (3, 3), (4, 4)],
    ),
    // multiline/repeat14
    ("(?m)$+", "", "\naa\n", &[(0, 0), (3, 3), (4, 4)]),
    // multiline/repeat14-crlf
    ("(?Rm)$+", "", "\naa\n", &[(0, 0), (3, 3), (4, 4)]),
    // multiline/repeat14-crlf-cr
    ("(?Rm)$+", "", "\raa\r", &[(0, 0), (3, 3), (4, 4)]),
    // multiline/repeat14-no-multi
    ("$+", "", "\naa\n", &[(4, 4)]),
    // multiline/repeat14-no-multi-crlf
    ("(?R)$+", "", "\naa\n", &[(4, 4)]),
    // multiline/repeat14-no-multi-crlf-cr
    ("(?R)$+", "", "\raa\r", &[(4, 4)]),
    // multiline/repeat15
    ("(?m)(?:$\\n)+", "", "\n\naaa\n\n", &[(0, 2), (5, 7)]),
    // multiline/repeat15-crlf
    ("(?Rm)(?:$\\n)+", "", "\n\naaa\n\n", &[(0, 2), (5, 7)]),
    // multiline/repeat15-crlf-cr
    ("(?Rm)(?:$\\r)+", "", "\r\raaa\r\r", &[(0, 2), (5, 7)]),
    // multiline/repeat15-no-multi
    ("(?:$\\n)+", "", "\n\naaa\n\n", &[]),
    // multiline/repeat15-no-multi-crlf
    ("(?R)(?:$\\n)+", "", "\n\naaa\n\n", &[]),
    // multiline/repeat15-no-multi-crlf-cr
    ("(?R)(?:$\\r)+", "", "\r\raaa\r\r", &[]),
    // multiline/repeat16
    (
        "(?m)(?:$\\n)*",
        "",
        "\n\naaa\n\n",
        &[(0, 2), (3, 3), (4, 4), (5, 7)],
    ),
    // multiline/repeat16-crlf
    (
        "(?Rm)(?:$\\n)*",
        "",
        "\n\naaa\n\n",
        &[(0, 2), (3, 3), (4, 4), (5, 7)],
    ),
    // multiline/repeat16-crlf-cr
    (
        "(?Rm)(?:$\\r)*",
        "",
        "\r\raaa\r\r",
        &[(0, 2), (3, 3), (4, 4), (5, 7)],
    ),
    // multiline/repeat16-no-multi
    (
        "(?:$\\n)*",
        "",
        "\n\naaa\n\n",
        &[
            (0, 0),
            (1, 1),
            (2, 2),
            (3, 3),
            (4, 4),
            (5, 5),
            (6, 6),
            (7, 7),
        ],
    ),
    // multiline/repeat16-no-multi-crlf
    (
        "(?R)(?:$\\n)*",
        "",
        "\n\naaa\n\n",
        &[
            (0, 0),
            (1, 1),
            (2, 2),
            (3, 3),
            (4, 4),
            (5, 5),
            (6, 6),
            (7, 7),
        ],
    ),
    // multiline/repeat16-no-multi-crlf-cr
    (
        "(?R)(?:$\\r)*",
        "",
        "\r\raaa\r\r",
        &[
            (0, 0),
            (1, 1),
            (2, 2),
            (3, 3),
            (4, 4),
            (5, 5),
            (6, 6),
            (7, 7),
        ],
    ),
    // multiline/repeat17
    ("(?m)(?:$\\n^)+", "", "\n\naaa\n\n", &[(0, 2), (5, 7)]),
    // multiline/repeat17-crlf
    ("(?Rm)(?:$\\n^)+", "", "\n\naaa\n\n", &[(0, 2), (5, 7)]),
    // multiline/repeat17-crlf-cr
    ("(?Rm)(?:$\\r^)+", "", "\r\raaa\r\r", &[(0, 2), (5, 7)]),
    // multiline/repeat17-no-multi
    ("(?:$\\n^)+", "", "\n\naaa\n\n", &[]),
    // multiline/repeat17-no-multi-crlf
    ("(?R)(?:$\\n^)+", "", "\n\naaa\n\n", &[]),
    // multiline/repeat17-no-multi-crlf-cr
    ("(?R)(?:$\\r^)+", "", "\r\raaa\r\r", &[]),
    // multiline/repeat18
    (
        "(?m)(?:^|$)+",
        "",
        "\n\naaa\n\n",
        &[(0, 0), (1, 1), (2, 2), (5, 5), (6, 6), (7, 7)],
    ),
    // multiline/repeat18-crlf
    (
        "(?Rm)(?:^|$)+",
        "",
        "\n\naaa\n\n",
        &[(0, 0), (1, 1), (2, 2), (5, 5), (6, 6), (7, 7)],
    ),
    // multiline/repeat18-crlf-cr
    (
        "(?Rm)(?:^|$)+",
        "",
        "\r\raaa\r\r",
        &[(0, 0), (1, 1), (2, 2), (5, 5), (6, 6), (7, 7)],
    ),
    // multiline/repeat18-no-multi
    ("(?:^|$)+", "", "\n\naaa\n\n", &[(0, 0), (7, 7)]),
    // multiline/repeat18-no-multi-crlf
    ("(?R)(?:^|$)+", "", "\n\naaa\n\n", &[(0, 0), (7, 7)]),
    // multiline/repeat18-no-multi-crlf-cr
    ("(?R)(?:^|$)+", "", "\r\raaa\r\r", &[(0, 0), (7, 7)]),
    // multiline/match-line-100
    (
        "(?m)^.+$",
        "",
        "aa\naaaaaaaaaaaaaaaaaaa\n",
        &[(0, 2), (3, 22)],
    ),
    // multiline/match-line-100-crlf
    (
        "(?Rm)^.+$",
        "",
        "aa\naaaaaaaaaaaaaaaaaaa\n",
        &[(0, 2), (3, 22)],
    ),
    // multiline/match-line-100-crlf-cr
    (
        "(?Rm)^.+$",
        "",
        "aa\raaaaaaaaaaaaaaaaaaa\r",
        &[(0, 2), (3, 22)],
    ),
    // no-unicode/case3
    ("[a-z]+", "i", "aAKaA", &[(0, 7)]),
    // no-unicode/negate1
    ("[^a]", "", "δ", &[(0, 2)]),
    // no-unicode/word-unicode
    ("\\w+", "", "aδ", &[(0, 3)]),
    // no-unicode/decimal-unicode
    ("\\d+", "", "1२३9", &[(0, 8)]),
    // no-unicode/space-unicode
    ("\\s+", "", " \u{1680}", &[(0, 4)]),
    // no-unicode/iter1-utf8
    ("", "", "☃", &[(0, 0), (3, 3)]),
    // regex-lite/empty-no-split-codepoint
    ("", "", "💩", &[(0, 0), (4, 4)]),
    // regression/unsorted-binary-search-100
    ("(?i-u)[a_]+", "", "A_", &[(0, 2)]),
    // regression/unsorted-binary-search-200
    ("(?i-u)[A_]+", "", "a_", &[(0, 2)]),
    // regression/unicode-case-lower-nocase-flag
    ("(?i)\\p{Ll}+", "", "ΛΘΓΔα", &[(0, 10)]),
    // regression/negated-char-class-100
    ("(?i)[^x]", "", "x", &[]),
    // regression/negated-char-class-200
    ("(?i)[^x]", "", "X", &[]),
    // regression/ascii-word-underscore
    ("[[:word:]]", "", "_", &[(0, 1)]),
    // regression/captures-repeat
    ("([a-f]){2}(?P<foo>[x-z])", "", "abx", &[(0, 3)]),
    // regression/alt-in-alt-100
    ("ab?|$", "", "az", &[(0, 1), (2, 2)]),
    // regression/alt-in-alt-200
    ("^(?:.*?)(?:\\n|\\r\\n?|$)", "", "ab\rcd", &[(0, 3)]),
    // regression/leftmost-first-prefix
    ("z*azb", "", "azb", &[(0, 3)]),
    // regression/many-alternates
    ("1|2|3|4|5|6|7|8|9|10|int", "", "int", &[(0, 3)]),
    // regression/word-boundary-alone-100
    (
        "\\b",
        "",
        "Should this (work?)",
        &[(0, 0), (6, 6), (7, 7), (11, 11), (13, 13), (17, 17)],
    ),
    // regression/word-boundary-alone-200
    (
        "\\b",
        "",
        "a b c",
        &[(0, 0), (1, 1), (2, 2), (3, 3), (4, 4), (5, 5)],
    ),
    // regression/partial-anchor
    ("^a|b", "", "ba", &[(0, 1)]),
    // regression/endl-or-word-boundary
    ("(?m:$)|(?-u:\\b)", "", "\u{6084e}", &[(4, 4)]),
    // regression/zero-or-end
    ("(?i-u:\\x00)|$", "", "\u{e682f}", &[(4, 4)]),
    // regression/y-or-endl
    ("(?i-u:y)|(?m:$)", "", "\u{b4331}", &[(4, 4)]),
    // regression/word-boundary-start-x
    ("(?u:\\b)^(?-u:X)", "", "X", &[(0, 1)]),
    // regression/word-boundary-ascii-start-x
    ("(?-u:\\b)^(?-u:X)", "", "X", &[(0, 1)]),
    // regression/partial-anchor-alternate-begin
    ("^a|z", "", "yyyyya", &[]),
    // regression/partial-anchor-alternate-end
    ("a$|z", "", "ayyyyy", &[]),
    // regression/lits-unambiguous-100
    ("(?:ABC|CDA|BC)X", "", "CDAX", &[(0, 4)]),
    // regression/lits-unambiguous-200
    (
        "((IMG|CAM|MG|MB2)_|(DSCN|CIMG))(?P<n>[0-9]+)$",
        "",
        "CIMG2341",
        &[(0, 8)],
    ),
    // regression/strange-anchor-non-complete-prefix
    ("a^{2}", "", "", &[]),
    // regression/strange-anchor-non-complete-suffix
    ("${2}a", "", "", &[]),
    // regression/captures-after-dfa-premature-end-100
    ("a(b*(X|$))?", "", "abcbX", &[(0, 1)]),
    // regression/captures-after-dfa-premature-end-200
    ("a(bc*(X|$))?", "", "abcbX", &[(0, 1)]),
    // regression/captures-after-dfa-premature-end-300
    ("(aa$)?", "", "aaz", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    // regression/captures-after-dfa-premature-end-400
    ("(a)\\d*\\.?\\d+\\b", "", "a0.0c", &[(0, 2)]),
    // regression/literal-panic
    (
        "typename type\\-parameter\\-[0-9]+\\-[0-9]+::.+",
        "",
        "test",
        &[],
    ),
    // regression/empty-flag-expr
    ("(?:(?:(?x)))", "", "", &[(0, 0)]),
    // regression/flags-are-unset
    (
        "(?:(?i)foo)|Bar",
        "",
        "foo Foo bar Bar",
        &[(0, 3), (4, 7), (12, 15)],
    ),
    // regression/empty-group-with-unicode
    ("(?:)Ј01", "", "zЈ01", &[(1, 5)]),
    // regression/word-boundary-weird
    (
        "\\b..\\b",
        "",
        "I have 12, he has 2!",
        &[(0, 2), (7, 9), (9, 11), (11, 13), (17, 19)],
    ),
    // regression/reverse-suffix-100
    ("[0-4][0-4][0-4]000", "", "153.230000", &[(4, 10)]),
    // regression/reverse-suffix-200
    ("[0-9][0-9][0-9]000", "", "153.230000\n", &[(4, 10)]),
    // regression/reverse-suffix-start-of-match-failure-010
    (".abb|b", "", "zabb", &[(0, 4)]),
    // regression/reverse-suffix-start-of-match-failure-011
    (".bb|b", "", "zabb", &[(1, 4)]),
    // regression/reverse-suffix-start-of-match-failure-012
    (".abb|b", "", "zzzabbz", &[(2, 6)]),
    // regression/reverse-suffix-start-of-match-failure-020
    ("\\s+\\w+bb|b", "", " zabb", &[(0, 5)]),
    // regression/reverse-suffix-start-of-match-failure-030
    ("(?:[a-wyz]{3}|[a-wyz]).b", "", "xaaabb", &[(1, 6)]),
    // regression/reverse-suffix-start-of-match-failure-040
    ("(?:[ac-z]{2}b[ac-z])?[ac-z]b", "", "!aabaab", &[(1, 7)]),
    // regression/reverse-suffix-start-of-match-failure-050
    ("(?:[a-z]cb|c)[a-z]*b", "", "!acbzb", &[(1, 6)]),
    // regression/reverse-suffix-required-class-separator-010
    ("\\w+\\s+Holmes", "", "abcHolmes xyz Holmes", &[(10, 20)]),
    // regression/reverse-suffix-required-class-separator-020
    ("(?:.abc)?a+b+c", "", "xabcabc", &[(0, 7)]),
    // regression/adjacent-line-boundary-100
    ("(?m)^(?:[^ ]+?)$", "", "line1\nline2", &[(0, 5), (6, 11)]),
    // regression/adjacent-line-boundary-200
    ("(?m)^(?:[^ ]+?)$", "", "A\nB", &[(0, 1), (2, 3)]),
    // regression/anchored-prefix-100
    ("^a[[:^space:]]", "", "a ", &[]),
    // regression/anchored-prefix-200
    ("^a[[:^space:]]", "", "foo boo a", &[]),
    // regression/anchored-prefix-300
    ("^-[a-z]", "", "r-f", &[]),
    // regression/aho-corasick-100
    (
        "samwise|sam|a|b|c|d|e|f|g|h|i|j|k|l|m|n|o|p|q|r|s|t|u|v|w|x|y|z|A|B|C|D|E|F|G|H|I|J|K|L|M|N|O|P|Q|R|S|T|U|V|W|X|Y|Z",
        "",
        "samwise",
        &[(0, 7)],
    ),
    // regression/interior-anchor-capture
    ("(a$)b$", "", "ab", &[]),
    // regression/i429-3-utf8
    ("(?:(?-u:\\B)|(?su:.))+", "", "\u{fef80}", &[(0, 0), (4, 4)]),
    // regression/fowler-basic154-unanchored
    ("a([bc]*)c*", "", "abc", &[(0, 3)]),
    // regression/word-boundary-interact-poorly-with-literal-optimizations
    (
        "(?i:(?:\\b|_)win(?:32|64|dows)?(?:\\b|_))",
        "",
        "ubi-Darwin-x86_64.tar.gz",
        &[],
    ),
    // regression/impossible-branch
    (".*[^\\s\\S]A|B", "", "B", &[(0, 1)]),
    // regression/captures-wrong-order
    ("(a){0}(a)", "", "a", &[(0, 1)]),
    // regression/negated-unicode-word-boundary-dfa-fail
    ("\\B.*", "", "!˗", &[(0, 3)]),
    // regression/missed-match
    ("e..+e.ee>", "", "Zeee.eZZZZZZZZeee>eeeeeee>", &[(1, 26)]),
    // regression/reverse-inner-plus-shorter-than-expected
    (
        "(?:(\\d+)[:.])?(\\d{1,2})[:.](\\d{2})",
        "",
        "102:12:39",
        &[(0, 9)],
    ),
    // regression/reverse-inner-short
    (
        "(?:([0-9][0-9][0-9]):)?([0-9][0-9]):([0-9][0-9])",
        "",
        "102:12:39",
        &[(0, 9)],
    ),
    // regression/reverse-inner-start-of-match-failure-010
    ("(?:..acbb|b)a(?:c|d)", "", "xzbacbbac", &[(1, 9)]),
    // regression/reverse-inner-start-of-match-failure-011
    ("(?:\\s+.\\w+acbb|b)a(?:c|d)", "", " xzbacbbac", &[(0, 10)]),
    // regression/reverse-inner-later-literal-010
    ("(?:..acbb|b)a(?:c|d)", "", "xzbacbbac", &[(1, 9)]),
    // regression/reverse-inner-start-of-match-failure-020
    ("(?:[ac-z]{3}|[ac-z])(?:aba|baa)", "", "!aaabaa", &[(1, 7)]),
    // regression/reverse-inner-required-class-separator-010
    (
        "\\w+\\s+Holmes\\s+\\w+",
        "",
        "abcHolmes xyz Holmes tail",
        &[(10, 25)],
    ),
    // regression/reverse-inner-required-class-separator-020
    ("(?:.abc)?a+b+c.*", "", "xabcabc", &[(0, 7)]),
    // regression/reverse-inner-leading-class-separator-010
    ("\\s[A-Za-z]{0,12}ing\\s", "", " xingabcing ", &[(0, 12)]),
    // regression/non-prefix-literal-quit-state
    (".+\\b\\n", "", "β77\n", &[(0, 5)]),
    // regression/hir-optimization-out-of-order-class
    ("^[[:alnum:]./-]+$", "", "a-b", &[(0, 3)]),
    // regression/improper-reverse-suffix-optimization
    (
        "(\\\\N\\{[^}]+})|([{}])",
        "",
        "hiya \\N{snowman} bye",
        &[(5, 16)],
    ),
    // unicode/literal1
    ("☃", "", "☃", &[(0, 3)]),
    // unicode/literal2
    ("☃+", "", "☃", &[(0, 3)]),
    // unicode/literal3
    ("☃+", "i", "☃", &[(0, 3)]),
    // unicode/literal4
    ("Δ", "i", "δ", &[(0, 2)]),
    // unicode/wb-100
    ("\\d\\b", "", "6δ", &[]),
    // unicode/wb-200
    ("\\d\\b", "", "6\u{1680}", &[(0, 1)]),
    // unicode/wb-300
    ("\\d\\B", "", "6δ", &[(0, 1)]),
    // unicode/wb-400
    ("\\d\\B", "", "6\u{1680}", &[]),
    // unicode/class1
    ("[☃Ⅰ]+", "", "☃", &[(0, 3)]),
    // unicode/class2
    ("\\pN", "", "Ⅰ", &[(0, 3)]),
    // unicode/class3
    ("\\pN+", "", "Ⅰ1Ⅱ2", &[(0, 8)]),
    // unicode/class4
    ("\\PN+", "", "abⅠ", &[(0, 2)]),
    // unicode/class5
    ("[\\PN]+", "", "abⅠ", &[(0, 2)]),
    // unicode/class6
    ("[^\\PN]+", "", "abⅠ", &[(2, 5)]),
    // unicode/class7
    ("\\p{Lu}+", "", "ΛΘΓΔα", &[(0, 8)]),
    // unicode/class8
    ("\\p{Lu}+", "i", "ΛΘΓΔα", &[(0, 10)]),
    // unicode/class9
    ("\\pL+", "", "ΛΘΓΔα", &[(0, 10)]),
    // unicode/class10
    ("\\p{Ll}+", "", "ΛΘΓΔα", &[(8, 10)]),
    // unicode/perl1
    ("\\w+", "", "dδd", &[(0, 4)]),
    // unicode/perl2
    ("\\w+", "", "⥡", &[]),
    // unicode/perl3
    ("\\W+", "", "⥡", &[(0, 3)]),
    // unicode/perl4
    ("\\d+", "", "1२३9", &[(0, 8)]),
    // unicode/perl5
    ("\\d+", "", "Ⅱ", &[]),
    // unicode/perl6
    ("\\D+", "", "Ⅱ", &[(0, 3)]),
    // unicode/perl7
    ("\\s+", "", "\u{1680}", &[(0, 3)]),
    // unicode/perl8
    ("\\s+", "", "☃", &[]),
    // unicode/perl9
    ("\\S+", "", "☃", &[(0, 3)]),
    // unicode/class-gencat1
    ("\\p{Cased_Letter}", "", "Ａ", &[(0, 3)]),
    // unicode/class-gencat2
    ("\\p{Close_Punctuation}", "", "❯", &[(0, 3)]),
    // unicode/class-gencat3
    ("\\p{Connector_Punctuation}", "", "⁀", &[(0, 3)]),
    // unicode/class-gencat4
    ("\\p{Control}", "", "\u{9f}", &[(0, 2)]),
    // unicode/class-gencat5
    ("\\p{Currency_Symbol}", "", "￡", &[(0, 3)]),
    // unicode/class-gencat6
    ("\\p{Dash_Punctuation}", "", "〰", &[(0, 3)]),
    // unicode/class-gencat7
    ("\\p{Decimal_Number}", "", "𑓙", &[(0, 4)]),
    // unicode/class-gencat8
    ("\\p{Enclosing_Mark}", "", "\u{a672}", &[(0, 3)]),
    // unicode/class-gencat9
    ("\\p{Final_Punctuation}", "", "⸡", &[(0, 3)]),
    // unicode/class-gencat10
    ("\\p{Format}", "", "\u{e007f}", &[(0, 4)]),
    // unicode/class-gencat11
    ("\\p{Initial_Punctuation}", "", "⸜", &[(0, 3)]),
    // unicode/class-gencat12
    ("\\p{Letter}", "", "Έ", &[(0, 2)]),
    // unicode/class-gencat13
    ("\\p{Letter_Number}", "", "ↂ", &[(0, 3)]),
    // unicode/class-gencat14
    ("\\p{Line_Separator}", "", "\u{2028}", &[(0, 3)]),
    // unicode/class-gencat15
    ("\\p{Lowercase_Letter}", "", "ϛ", &[(0, 2)]),
    // unicode/class-gencat16
    ("\\p{Mark}", "", "\u{e01ef}", &[(0, 4)]),
    // unicode/class-gencat18
    ("\\p{Modifier_Letter}", "", "𖭃", &[(0, 4)]),
    // unicode/class-gencat19
    ("\\p{Modifier_Symbol}", "", "🏿", &[(0, 4)]),
    // unicode/class-gencat20
    ("\\p{Nonspacing_Mark}", "", "\u{1e94a}", &[(0, 4)]),
    // unicode/class-gencat21
    ("\\p{Number}", "", "⓿", &[(0, 3)]),
    // unicode/class-gencat22
    ("\\p{Open_Punctuation}", "", "｟", &[(0, 3)]),
    // unicode/class-gencat23
    ("\\p{Other}", "", "\u{bc9}", &[(0, 3)]),
    // unicode/class-gencat24
    ("\\p{Other_Letter}", "", "ꓷ", &[(0, 3)]),
    // unicode/class-gencat25
    ("\\p{Other_Number}", "", "㉏", &[(0, 3)]),
    // unicode/class-gencat26
    ("\\p{Other_Punctuation}", "", "𞥞", &[(0, 4)]),
    // unicode/class-gencat27
    ("\\p{Other_Symbol}", "", "⅌", &[(0, 3)]),
    // unicode/class-gencat28
    ("\\p{Paragraph_Separator}", "", "\u{2029}", &[(0, 3)]),
    // unicode/class-gencat29
    ("\\p{Private_Use}", "", "\u{10fffd}", &[(0, 4)]),
    // unicode/class-gencat30
    ("\\p{Punctuation}", "", "𑁍", &[(0, 4)]),
    // unicode/class-gencat31
    ("\\p{Separator}", "", "\u{3000}", &[(0, 3)]),
    // unicode/class-gencat32
    ("\\p{Space_Separator}", "", "\u{205f}", &[(0, 3)]),
    // unicode/class-gencat33
    ("\\p{Spacing_Mark}", "", "𖽾", &[(0, 4)]),
    // unicode/class-gencat34
    ("\\p{Symbol}", "", "⯈", &[(0, 3)]),
    // unicode/class-gencat35
    ("\\p{Titlecase_Letter}", "", "ῼ", &[(0, 3)]),
    // unicode/class-gencat36
    ("\\p{Unassigned}", "", "\u{10ffff}", &[(0, 4)]),
    // unicode/class-gencat37
    ("\\p{Uppercase_Letter}", "", "Ꝋ", &[(0, 3)]),
    // utf8/empty-utf8yes
    ("", "", "☃", &[(0, 0), (3, 3)]),
    // word-boundary-special/word-start-unicode-010
    ("\\b{start}", "", "a", &[(0, 0)]),
    // word-boundary-special/word-start-unicode-020
    ("\\b{start}", "", "a ", &[(0, 0)]),
    // word-boundary-special/word-start-unicode-030
    ("\\b{start}", "", " a ", &[(1, 1)]),
    // word-boundary-special/word-start-unicode-040
    ("\\b{start}", "", "", &[]),
    // word-boundary-special/word-start-unicode-050
    ("\\b{start}", "", "ab", &[(0, 0)]),
    // word-boundary-special/word-start-unicode-060
    ("\\b{start}", "", "𝛃", &[(0, 0)]),
    // word-boundary-special/word-start-unicode-070
    ("\\b{start}", "", " 𝛃 ", &[(1, 1)]),
    // word-boundary-special/word-start-unicode-080
    ("\\b{start}", "", "𝛃𐆀", &[(0, 0)]),
    // word-boundary-special/word-start-unicode-090
    ("\\b{start}", "", "𝛃b", &[(0, 0)]),
    // word-boundary-special/word-start-unicode-110
    ("\\b{start}", "", "b𝛃", &[(0, 0)]),
    // word-boundary-special/word-end-unicode-010
    ("\\b{end}", "", "a", &[(1, 1)]),
    // word-boundary-special/word-end-unicode-020
    ("\\b{end}", "", "a ", &[(1, 1)]),
    // word-boundary-special/word-end-unicode-030
    ("\\b{end}", "", " a ", &[(2, 2)]),
    // word-boundary-special/word-end-unicode-040
    ("\\b{end}", "", "", &[]),
    // word-boundary-special/word-end-unicode-050
    ("\\b{end}", "", "ab", &[(2, 2)]),
    // word-boundary-special/word-end-unicode-060
    ("\\b{end}", "", "𝛃", &[(4, 4)]),
    // word-boundary-special/word-end-unicode-070
    ("\\b{end}", "", " 𝛃 ", &[(5, 5)]),
    // word-boundary-special/word-end-unicode-080
    ("\\b{end}", "", "𝛃𐆀", &[(4, 4)]),
    // word-boundary-special/word-end-unicode-090
    ("\\b{end}", "", "𝛃b", &[(5, 5)]),
    // word-boundary-special/word-end-unicode-110
    ("\\b{end}", "", "b𝛃", &[(5, 5)]),
    // word-boundary-special/word-start-half-unicode-010
    ("\\b{start-half}", "", "a", &[(0, 0)]),
    // word-boundary-special/word-start-half-unicode-020
    ("\\b{start-half}", "", "a ", &[(0, 0), (2, 2)]),
    // word-boundary-special/word-start-half-unicode-030
    ("\\b{start-half}", "", " a ", &[(0, 0), (1, 1), (3, 3)]),
    // word-boundary-special/word-start-half-unicode-040
    ("\\b{start-half}", "", "", &[(0, 0)]),
    // word-boundary-special/word-start-half-unicode-050
    ("\\b{start-half}", "", "ab", &[(0, 0)]),
    // word-boundary-special/word-start-half-unicode-060
    ("\\b{start-half}", "", "𝛃", &[(0, 0)]),
    // word-boundary-special/word-start-half-unicode-070
    ("\\b{start-half}", "", " 𝛃 ", &[(0, 0), (1, 1), (6, 6)]),
    // word-boundary-special/word-start-half-unicode-080
    ("\\b{start-half}", "", "𝛃𐆀", &[(0, 0), (8, 8)]),
    // word-boundary-special/word-start-half-unicode-090
    ("\\b{start-half}", "", "𝛃b", &[(0, 0)]),
    // word-boundary-special/word-start-half-unicode-110
    ("\\b{start-half}", "", "b𝛃", &[(0, 0)]),
    // word-boundary-special/word-end-half-unicode-010
    ("\\b{end-half}", "", "a", &[(1, 1)]),
    // word-boundary-special/word-end-half-unicode-020
    ("\\b{end-half}", "", "a ", &[(1, 1), (2, 2)]),
    // word-boundary-special/word-end-half-unicode-030
    ("\\b{end-half}", "", " a ", &[(0, 0), (2, 2), (3, 3)]),
    // word-boundary-special/word-end-half-unicode-040
    ("\\b{end-half}", "", "", &[(0, 0)]),
    // word-boundary-special/word-end-half-unicode-050
    ("\\b{end-half}", "", "ab", &[(2, 2)]),
    // word-boundary-special/word-end-half-unicode-060
    ("\\b{end-half}", "", "𝛃", &[(4, 4)]),
    // word-boundary-special/word-end-half-unicode-070
    ("\\b{end-half}", "", " 𝛃 ", &[(0, 0), (5, 5), (6, 6)]),
    // word-boundary-special/word-end-half-unicode-080
    ("\\b{end-half}", "", "𝛃𐆀", &[(4, 4), (8, 8)]),
    // word-boundary-special/word-end-half-unicode-090
    ("\\b{end-half}", "", "𝛃b", &[(5, 5)]),
    // word-boundary-special/word-end-half-unicode-110
    ("\\b{end-half}", "", "b𝛃", &[(5, 5)]),
    // word-boundary/wb29
    ("(?-u:\\b).$", "", "x", &[(0, 1)]),
    // word-boundary/wb34
    ("^(?-u:\\b).$", "", "x", &[(0, 1)]),
    // word-boundary/wb35
    ("^(?-u:\\b).(?-u:\\b)$", "", "x", &[(0, 1)]),
    // word-boundary/wb37
    ("^^^^^(?-u:\\b).$$$$$", "", "x", &[(0, 1)]),
    // word-boundary/wb39
    (
        "^^^^^(?-u:\\b\\b\\b).(?-u:\\b\\b\\b)$$$$$",
        "",
        "x",
        &[(0, 1)],
    ),
    // word-boundary/wb40
    ("(?-u:\\b).+(?-u:\\b)", "", "$$abc$$", &[(2, 5)]),
    // word-boundary/unicode1
    ("\\bx\\b", "", "«x", &[(2, 3)]),
    // word-boundary/unicode2
    ("\\bx\\b", "", "x»", &[(0, 1)]),
    // word-boundary/unicode3
    ("\\bx\\b", "", "áxβ", &[]),
    // word-boundary/unicode4
    ("\\Bx\\B", "", "áxβ", &[(2, 3)]),
    // word-boundary/unicode5
    ("\\b", "", "0\u{7ef5e}", &[(0, 0), (1, 1)]),
    // word-boundary/unicode5-not
    ("\\B", "", "0\u{7ef5e}", &[(5, 5)]),
    // word-boundary/unicode6
    (
        "\\b[0-9]+\\b",
        "",
        "foo 123 bar 456 quux 789",
        &[(4, 7), (12, 15), (21, 24)],
    ),
    // word-boundary/unicode7
    (
        "\\b[0-9]+\\b",
        "",
        "foo 123 bar a456 quux 789",
        &[(4, 7), (22, 25)],
    ),
    // word-boundary/unicode8
    (
        "\\b[0-9]+\\b",
        "",
        "foo 123 bar 456a quux 789",
        &[(4, 7), (22, 25)],
    ),
];

/// Шаблоны из `testdata`, которые крейт принимает, а порт отклоняет: свойства не поддержаны.
const UNSUPPORTED: &[&str] = &[
    "\\p{Math}",
    "\\p{Emoji}",
    "\\p{emoji}",
    "\\p{extendedpictographic}",
    "\\p{extendedpictographic}",
    "\\p{grapheme_cluster_break=prepend}",
    "\\p{gcb=regional_indicator}",
    "\\p{gcb=ri}",
    "\\p{regionalindicator}",
    "\\p{gcb=lvt}",
    "\\p{gcb=zwj}",
    "\\p{word_break=Hebrew_Letter}",
    "\\p{wb=hebrewletter}",
    "\\p{wb=ExtendNumLet}",
    "\\p{wb=WSegSpace}",
    "\\p{wb=numeric}",
    "\\p{sentence_break=Lower}",
    "\\p{sb=lower}",
    "\\p{sb=Close}",
    "\\p{sb=Close}",
    "\\p{sb=SContinue}",
];

/// Код 1С, случаи из тестов оригинала и найденное фаззингом.
const OWN: &[Case] = &[
    ("\\W", "", "ß70 ", &[(4, 5)]),
    (".\\r", "", "中\r", &[(0, 4)]),
    (".\\r", "", "é\r\n", &[(0, 3)]),
    ("\\p{any}Σ", "", "ßΣ", &[(0, 4)]),
    ("\\p{any}Σ", "", "😀Σσ", &[(0, 6)]),
    ("\\W(?is)П", "", "ё п", &[(2, 5)]),
    ("\\W(?is)П", "", "😀п", &[(0, 6)]),
    (
        "port:\\s*\\d+",
        "m",
        "host: 10.0.0.1\nport: 8080\nname: example\n",
        &[(15, 25)],
    ),
    (
        "^port:",
        "m",
        "host: 10.0.0.1\nport: 8080\nname: example\n",
        &[(15, 20)],
    ),
    ("8080$", "m", "port: 8080\nname: x\n", &[(6, 10)]),
    ("8080$", "m", "port: 8080\r\n", &[]),
    ("(?i)вызов", "", "ᲀызов\r\nВЫЗОВ", &[(0, 11), (13, 23)]),
    ("(?i)вызов", "", "вызов\0", &[(0, 10)]),
    ("(?i)вызов", "", "\u{feff}вызов", &[(3, 13)]),
    ("(?i)вызов|x", "", "ВыЗоВ X", &[(0, 10), (11, 12)]),
    (
        "^def bar",
        "m",
        "import os\n\ndef bar():\n    return 1\n",
        &[(11, 18)],
    ),
    (
        "^use std::sync::Arc;$",
        "m",
        "use std::sync::Arc;\r\n\r\nfn bar() {\r\n",
        &[],
    ),
    (
        "^use std::sync::Arc;$",
        "m",
        "use std::sync::Arc;\n",
        &[(0, 19)],
    ),
    ("^fn bar\\(\\) \\{$", "", "fn bar() {", &[(0, 10)]),
    (
        "^    return x",
        "m",
        "def foo(x, y):\n    return x + y",
        &[(15, 27)],
    ),
    ("^    return x \\+ y$", "", "    return x + y", &[(0, 16)]),
    (
        "(?i)Модуль\\.Метод\\(",
        "",
        "    модуль.метод(Параметр);",
        &[(4, 28)],
    ),
    ("(?i)Модуль\\.Метод\\(", "", "МодульXМетод(", &[]),
    (
        "Функция\\s+\\w+",
        "",
        "Функция  Получить_Данные2(А) Экспорт",
        &[(0, 46)],
    ),
    ("Функция\\s+\\w+", "", "функция Х", &[]),
    (
        "(?i)^\\s*(процедура|функция)\\s+([а-яё_]\\w*)\\s*\\(",
        "m",
        "Процедура А()\nКонецПроцедуры\n\n  ФУНКЦИЯ Ёлка (Б) Экспорт\nКонецФункции",
        &[(0, 22), (53, 81)],
    ),
    (
        "значениезаполнено",
        "i",
        "Если ЗначениеЗаполнено(Ссылка) Тогда",
        &[(9, 43)],
    ),
    (
        "\\bСсылка\\b",
        "",
        "Ссылка, СсылкаНа, ТаблицаСсылка.Ссылка",
        &[(0, 12), (59, 71)],
    ),
    (
        "(?i)\\bконец(если|цикла)\\b",
        "",
        "КонецЕсли; конеццикла КОНЕЦЕСЛИ_ КонецПопытки",
        &[(0, 18), (20, 40)],
    ),
    ("[А-я]+", "", "Ёлка и ёж", &[(2, 8), (9, 11), (14, 16)]),
    ("(?i)[а-я]+", "", "Ёлка и ЁЖ", &[(2, 8), (9, 11), (14, 16)]),
    ("\\d+", "", "12 ٣٤ ५", &[(0, 2), (3, 7), (8, 11)]),
    ("[[:alpha:]]+", "", "Модуль abc", &[(13, 16)]),
    ("[\\w&&[^\\d_]]+", "", "Док_12Б", &[(0, 6), (9, 11)]),
    (
        "[а-я--[аеиоуыэюя]]+",
        "",
        "контрагент",
        &[(0, 2), (4, 10), (12, 14), (16, 20)],
    ),
    ("a|ab", "", "ab", &[(0, 1)]),
    ("ab|a", "", "ab", &[(0, 2)]),
    ("(a+?)(b*)", "", "aaabbb", &[(0, 1), (1, 2), (2, 6)]),
    ("(?U)a+", "", "aaa", &[(0, 1), (1, 2), (2, 3)]),
    ("(?U)a+?", "", "aaa", &[(0, 3)]),
    ("a{2,3}?", "", "aaaaa", &[(0, 2), (2, 4)]),
    ("(|a)+", "", "aaa", &[(0, 0), (1, 1), (2, 2), (3, 3)]),
    ("(a|)+", "", "aaa", &[(0, 3)]),
    ("(?:a*)*b", "", "aaab", &[(0, 4)]),
    ("(a*)*", "", "aab", &[(0, 2), (3, 3)]),
    ("(?x) a  b # хвост\n c", "", "abc", &[(0, 3)]),
    ("(?s).+", "", "а\nб", &[(0, 5)]),
    (".+", "", "а\nб\r\nв", &[(0, 2), (3, 6), (7, 9)]),
    ("\\Aа|а\\z", "m", "а\nа\nа", &[(0, 2), (6, 8)]),
    ("^", "m", "а\nб\n", &[(0, 0), (3, 3), (6, 6)]),
    ("$", "m", "а\nб\n", &[(2, 2), (5, 5), (6, 6)]),
    ("", "", "жа", &[(0, 0), (2, 2), (4, 4)]),
    ("", "", "", &[(0, 0)]),
    ("\\b", "", "да, нет", &[(0, 0), (4, 4), (6, 6), (12, 12)]),
    ("\\B", "", "да", &[(2, 2)]),
    ("(?i)ss", "", "ſS ß", &[(0, 3)]),
    ("(?i)k", "", "Kk", &[(0, 3), (3, 4)]),
    ("(?i)ς", "", "Σσς", &[(0, 2), (2, 4), (4, 6)]),
    ("(?i-u)k", "", "KK", &[(3, 4)]),
    (
        "(?mR)^.*$",
        "",
        "а\r\nб\rв\n",
        &[(0, 2), (4, 6), (7, 9), (10, 10)],
    ),
    ("<%[^%]*%>", "", "<% а %> <%%>", &[(0, 8), (9, 13)]),
    (
        "&(НаКлиенте|НаСервере(БезКонтекста)?)",
        "",
        "&НаСервереБезКонтекста\n&НаКлиенте",
        &[(0, 43), (44, 63)],
    ),
    (
        "\"(?:[^\"]|\"\")*\"",
        "",
        "А = \"один \"\"два\"\" три\" + \"\";",
        &[(5, 33), (36, 38)],
    ),
    (
        "(?i)выбрать(\\s|.)*?\\bиз\\b",
        "",
        "ВЫБРАТЬ\n  Т.Ссылка КАК Ссылка\nИЗ Документ.Счет КАК Т",
        &[(0, 57)],
    ),
];

/// Случайные шаблоны фаззинга.
const RANDOM: &[Case] = &[
    (
        "\\p{any}{1}",
        "m",
        "\\{\u{301}\t{\\İ{",
        &[
            (0, 1),
            (1, 2),
            (2, 4),
            (4, 5),
            (5, 6),
            (6, 7),
            (7, 9),
            (9, 10),
        ],
    ),
    ("\0[S\\*[О][[\\]_~]--Kßς]]??", "", ".\0SS", &[(1, 2)]),
    ("п$", "", "$K\u{85}$ẞп", &[(8, 10)]),
    ("\\D\\PL{3}[^0-- -~^]", "", "foobarı0-\r\rё ", &[(6, 12)]),
    ("\\ .{3}", "m", " a😀B\t", &[(0, 7)]),
    ("\\pM*?.", "mi", "ı😀ςσ", &[(0, 2), (2, 6), (6, 8), (8, 10)]),
    (
        "\\p{isLu}",
        "",
        "s\u{2028}bfoobar0ıııЁПé}",
        &[(18, 20), (20, 22)],
    ),
    (
        "\t",
        "i",
        "\tё\tΣσΣ\t.(\t",
        &[(0, 1), (3, 4), (10, 11), (13, 14)],
    ),
    (".a??S", "", "П?٣SSıııı(?S?aB-", &[(3, 6), (16, 18)]),
    (
        ".\\p{sc!=Cyrl}",
        "",
        "=\u{2028}ẞПроцедура0",
        &[(0, 4), (23, 26)],
    ),
    ("Р\\W{1,}\\bё{0,}", "mi", "bоОΣ😀😀😀😀 \0р-b", &[(25, 28)]),
    ("\\)", "m", "Σ\\Kоſ7П\\B)Σ", &[(13, 14)]),
    (
        "(?:\\Wİ|\\.){0,}[п\\p{sc!=Cyrl}].",
        "m",
        "_\u{85}٣([",
        &[(0, 3), (3, 6)],
    ),
    ("О.\\pN*", "m", "a\r\rПроцедураОp\r\0Ё(", &[(21, 24)]),
    (
        "(?P<n347>foobar^{2}||.\\p{L u}(?mR)|\\PLς)\\.+?",
        "m",
        "?0é",
        &[],
    ),
    ("b", "", "Skſ😀bb\0Пẞ٣²", &[(8, 9), (9, 10)]),
    (
        "\\?",
        "",
        "__\u{85}Процедура?ß?ё0É\tПроцедура\\",
        &[(22, 23), (25, 26)],
    ),
    (
        "[^\\PL&&[:print:]]",
        "",
        "LfoobarП",
        &[
            (0, 1),
            (1, 2),
            (2, 3),
            (3, 4),
            (4, 5),
            (5, 6),
            (6, 7),
            (7, 9),
        ],
    ),
    (
        "(?P<n101>(?:a٣+??.|.+?{1,}|)a)Пẞ{3}",
        "m",
        "\u{200d}\u{301}Процедура٣ßcccc",
        &[],
    ),
    ("\u{301}", "", "\r\nςKKKо\u{301}пK", &[(15, 17)]),
    ("\\w", "m", "K中²", &[(0, 1), (1, 4)]),
    ("\\p{Cyrillic}", "", "²²²😀ё", &[(10, 12)]),
    ("ſ", "", "\u{301}\u{301}ſſff", &[(4, 6), (6, 8)]),
    (
        ".",
        "",
        "\0a中\u{2028}\u{2028}==",
        &[(0, 1), (1, 2), (2, 5), (5, 8), (8, 11), (11, 12), (12, 13)],
    ),
    (
        "[^[:^lower:]а-я\\u043F]{3}{0,1}a",
        "",
        "ЁЁfoobarрпKKK",
        &[(5, 9)],
    ),
    (
        "\\[",
        "",
        " -оB\u{200d}\u{2028}中[о[",
        &[(14, 15), (17, 18)],
    ),
    ("foo\\b{end}.\\>", "", "٣é0ςΣ_d\nKſb", &[]),
    (
        "[^\u{200d}Ё&&=][\\/\\p{Lu}\\p{Latin}]",
        "i",
        "ıIAЁОпKKKKП\\",
        &[(0, 3), (3, 6), (6, 10), (10, 16), (16, 22)],
    ),
    (
        "\\pZ",
        "",
        "КонецПроцедурыk\r\nſ=sПFOOBARоſZ   п",
        &[(48, 49), (49, 50), (50, 51)],
    ),
    (
        "中??{1}\\pL",
        "",
        "ffffРß",
        &[(0, 1), (1, 2), (2, 3), (3, 4), (4, 6), (6, 8)],
    ),
    (
        "-",
        "mi",
        "foo---КонецПроцедурыé-f\u{301}",
        &[(3, 4), (4, 5), (5, 6), (36, 37)],
    ),
    (
        "\u{200d}",
        "m",
        "п\u{200d}BО\u{200d}AКонецПроцедурыfoo",
        &[(2, 5), (8, 11)],
    ),
    ("as+?", "i", "aaО7s", &[]),
    ("Р[[:graph:]&&\\]--][:space:]]foobar", "mi", "рf7K]:k", &[]),
    (
        "Ё",
        "i",
        "((((bПроцедураЁ\u{200d}\u{200d}\u{200d}fooЁaрёЁ😀\u{301}",
        &[(23, 25), (37, 39), (42, 44), (44, 46)],
    ),
    (
        "(?:\\xE9[-é]{0,1}|.)",
        "",
        "中0İk\rk",
        &[(0, 3), (3, 4), (4, 6), (6, 7), (7, 8), (8, 9)],
    ),
    ("k", "i", " ẞkſkрSSSSςςςςSA", &[(4, 5), (7, 8)]),
    (
        "[.\\-[^\\pN^]]\\}{0,}\\D",
        "",
        "^\u{200d}_²((((Kẞẞ\r\nSS\t[s]",
        &[
            (1, 5),
            (7, 9),
            (9, 11),
            (11, 15),
            (15, 19),
            (19, 21),
            (21, 23),
            (23, 25),
        ],
    ),
    (
        "\\b{1,}",
        "i",
        "Рİ}рпппſ{\t\\\rbО\0",
        &[(0, 0), (4, 4), (5, 5), (15, 15), (19, 19), (22, 22)],
    ),
    (
        "\r|\\<(\\*{0,2}\\P{Ll}|\\p{ascii}|K\\p{Nd}K|\\ba{1,})",
        "",
        "\\}\u{85}²İİİİЁ\\",
        &[(6, 8)],
    ),
    (
        ".|(?m)ſ",
        "",
        "ſSſΣ=Пёı",
        &[
            (0, 2),
            (2, 3),
            (3, 5),
            (5, 7),
            (7, 8),
            (8, 10),
            (10, 12),
            (12, 14),
        ],
    ),
    (
        "КонецПроцедуры(?:[ -~[[[:xdigit:]]--σ&&b]]\\P{any})",
        "i",
        "accc7\u{85}ед²²²[",
        &[],
    ),
    (
        "(?P<n520>\r|[[\\p{Nd}А-Яa-z#]]|\r\n{2,}?)S\\{|п|\\p{any}",
        "",
        "ßΣıSPnА",
        &[(0, 2), (2, 4), (4, 6), (6, 7), (7, 8), (8, 9), (9, 11)],
    ),
    (
        "\\b{end}²{0,2}",
        "",
        "foo\0bЁ²0中σ",
        &[(3, 3), (7, 9), (15, 15)],
    ),
    (
        "\\t{0}[^\\p{any}Ａ-Ｚ\\PL\\P{any}]",
        "",
        "Процедура-ооA    \u{301}i\u{307}Bσσσσ",
        &[],
    ),
    ("ſ|-", "", "-中-SЁ|FOO=٣٣٣\nр", &[(0, 1), (4, 5)]),
    ("\\?\\p{Nd}=", "", "中dßKBBBBb\r\n", &[]),
    ("[^&\\u043F]?", "i", "Aß-", &[(0, 1), (1, 3), (3, 4)]),
    (
        "(?:.|\\pN[Ａ-Ｚ-\\]])Σ{0,1}",
        "i",
        "]foobar",
        &[(0, 1), (1, 2), (2, 3), (3, 4), (4, 5), (5, 6), (6, 7)],
    ),
    (
        "[^\\P{any}[[:print:]\\pZ[\\PL\\x00-\\x7F~~~]ẞ]]|A(?:\\Ba|\\]{2}\\.)",
        "",
        "\0Kёёёё",
        &[(2, 4), (4, 6), (6, 8), (8, 10)],
    ),
    (
        "[[:graph:]][\\sk\na-c]",
        "",
        "\tB-:中РРРfoobarſ\u{200d}",
        &[(15, 17)],
    ),
    ("п.", "", "中Р中 ².пẞẞẞё", &[(12, 17)]),
    (
        ".{2,}?",
        "",
        "пппп2σς?中s",
        &[(0, 4), (4, 8), (8, 11), (11, 14), (14, 18)],
    ),
    (
        "${0,2}.(п*?Ё\\pP.??|a{2,}?Ёb{0,2}7+?|()\\pS)",
        "",
        "\rK😀=",
        &[(1, 6)],
    ),
    ("ı", "i", "Ё ık²\nkКонецПроцедуры²中٣", &[(3, 5)]),
    ("\\pP{1,3}?[\\P{any}😀]", "", "\n.", &[]),
    ("\\>[^é7]", "", "a7B^K", &[(3, 4)]),
    ("[^ё-ё]${1}", "", "ПроцедураОı", &[(20, 22)]),
    (".\\z", "", "Kп\u{200d}", &[(3, 6)]),
    ("[\\d]B{0,1}", "i", "\u{85}\r\nc7", &[(5, 6)]),
    ("a", "", "=foobar a", &[(5, 6), (8, 9)]),
    (
        ".",
        "m",
        "0О.Рfoo",
        &[(0, 1), (1, 3), (3, 4), (4, 6), (6, 7), (7, 8), (8, 9)],
    ),
    (
        ".(?P<n646>[^\\u043F])",
        "",
        "\u{200d}0σσ7777BK²",
        &[(0, 4), (4, 8), (8, 10), (10, 12), (12, 16)],
    ),
    (
        "ς(?:\\w*?Р{0,1}|(a?|\\s\\b{end}?|\\&*)|s[\\PL\\S ]{1,3}?$٣)",
        "",
        "\u{2028}K😀😀😀😀ооооbпAAς|٣{Оσ",
        &[(35, 37)],
    ),
    (
        "ς",
        "",
        "ςПроцедураПẞςо\tfoofoo😀😀😀= ",
        &[(0, 2), (25, 27)],
    ),
    (
        "(?:Процедура|ı|(?P<n31>a||a+?)+?.){0,}",
        "m",
        "д0_",
        &[(0, 4)],
    ),
    ("ß", "", "7пß", &[(3, 5)]),
    (
        "(?:\n😀{0}п?\\z*|(?-u)р{2}(?-U)|foo\\(+?\t|\r\n)",
        "",
        "7\nİ\r\n?o\rΣ\n",
        &[(1, 2), (4, 6), (11, 12)],
    ),
    (".(?-m)", "i", "ёёB", &[(0, 2), (2, 4), (4, 5)]),
    ("[é]", "i", "о\nẞfoobarẞéa]٣О", &[(15, 17)]),
    (
        ".\\>(-+\n(?-U:a{0,}A{1}\\z|.*)|é?\\pS|.^|)",
        "",
        "\t\nёS٣",
        &[(5, 7)],
    ),
    ("О", "", "О\t\u{2028} \u{2028}\u{200d}٣kППП", &[(0, 2)]),
    (
        "²+?(?:\\p{isLu}?.\\()*?(?:${1,}|\\|*?\\p{Nd}a|)(?-U:)",
        "",
        "d²²AΣКОНЕЦПРОЦЕДУРЫ\r7ſ",
        &[(1, 3), (3, 5)],
    ),
    (
        "\\pL",
        "i",
        "中П\u{301}²σſſ",
        &[(0, 3), (3, 5), (9, 11), (11, 13), (13, 15)],
    ),
    ("[\\n-\\r]|\t\\p{Lu}", "m", "bß_.", &[]),
    ("\\p{L u}Σ|a", "mi", "KKσσσςſ", &[(1, 4), (4, 8)]),
    ("\\#{0,1}K|\\.о{1}\\fa", "", "KA\0\\РРР#", &[(0, 3)]),
    (
        "\\pN{2,}?О|\\b.",
        "",
        "\u{301}7П,.éfffПроцедураK",
        &[(0, 2), (5, 6), (7, 9)],
    ),
    ("ё", "i", "ёK-ёё", &[(0, 2), (6, 8), (8, 10)]),
    ("ё", "m", "٣ёёı-\u{200d}=A_пßßS", &[(2, 4), (4, 6)]),
    ("Σ", "", "Σ.ſ", &[(0, 2)]),
    ("c", "m", "B___Kc\r\nёffffо", &[(7, 8)]),
    ("\\pL{3}", "i", "=SS\u{200d}{ẞппОРςоa", &[(7, 14), (14, 20)]),
    ("c??²?[^[а-я]\\#]{3}", "m", "?[²²²", &[(0, 4)]),
    ("\\pM\n\t{2}", "m", "ёσ\0=\u{2028}A\n\u{2028}ẞ\\", &[]),
    (
        "[\\p{gc=Lu}ς]|٣s{1,}|a{0,1}[ё^\\pZ]a\\b{start-half}{0,2}",
        "m",
        "ёё٣1\r\n7σКонецПроцедуры\u{2028}ппппς",
        &[(12, 14), (22, 24), (51, 53)],
    ),
    ("s+?", "", "foobarПроцедурапs", &[(26, 27)]),
    (
        "\\b{end}[²[:print:][^\\p{Cyrillic}]О]",
        "",
        "ı\u{85}КонецПроцедуры\tslbck\n\n\né\\",
        &[(2, 4), (32, 33), (38, 39), (43, 44)],
    ),
    ("\\(", "", "(0中中_fff\u{301}\tB", &[(0, 1)]),
    ("Р\\ ", "", "S Р 中__\0bРПbσ", &[(2, 5)]),
    (
        "[ẞs[\\#\\v[]\\pN]--[\\)#\\a\\]]]Σ]",
        "i",
        "aaa\n\n\n\n[\r\n_\u{2028} S中ПроцедураK",
        &[(15, 16)],
    ),
    ("О[^[\\v\\S]&&ẞ]", "", "Оv", &[(0, 3)]),
    ("\\r", "m", "f\r\nёёё²²\0\tB", &[(1, 2)]),
    (
        "\\<[А-Я^\\x00-\\x7F]",
        "",
        "\\sПППb😀😀😀😀ßAAA\r\r0K",
        &[(1, 2), (32, 33)],
    ),
    ("Ba\\(\\d", "", "a(\\ſσ00", &[]),
    (
        "[\\s[:lower:]]*.[[а-п]&ё-ё]",
        "m",
        "w中中中٣7ıKA*КонецПроцедурыs",
        &[(20, 24), (24, 28), (32, 36), (36, 40)],
    ),
    ("[#[:punct:]7]", "i", ":ςППП\u{301}\u{200d}٣", &[(0, 1)]),
    (
        "İ(?P<n383>(?P<n590>={1,}?)\u{200d}*)|[Ａ-Ｚ[K_\\P{Ll}a-c]]*{1,}",
        "",
        "-aΣl_",
        &[(0, 4), (5, 6)],
    ),
    (
        ".{1,3}?",
        "",
        "{ſ= .?{ſ",
        &[
            (0, 1),
            (1, 3),
            (3, 4),
            (4, 5),
            (5, 6),
            (6, 7),
            (7, 8),
            (8, 10),
        ],
    ),
    ("\\S{0,}", "", "\t,K", &[(0, 0), (1, 5)]),
    ("Ё", "i", "BоЁ😀.Ё((Рk", &[(3, 5), (10, 12)]),
    (
        "_(||\\>[ſ]\n|\\(B)(_foo\t|\\zП{1,}|О){0,2}о",
        "",
        "КонецПроцедурыA)_",
        &[],
    ),
    (
        "\\A",
        "",
        "\u{301}\u{301}AA\0A7\\Процедура\\7.foobarП",
        &[(0, 0)],
    ),
    (".П", "i", "c.=.П\u{85}ss\u{200d}foo7", &[(3, 6)]),
    (
        "\u{2028}",
        "i",
        "😀\u{2028}роП\u{2028}\u{2028}\r\u{2028}foobar",
        &[(4, 7), (13, 16), (16, 19), (20, 23)],
    ),
    ("S|$Ё", "", "ЁÉSSS0ff", &[(4, 5), (5, 6), (6, 7)]),
    ("\\pC", "", "ςςςς0İςſ\\\t😀😀😀😀п0²s中", &[(16, 17)]),
    ("П*", "i", "ПППЁ", &[(0, 6), (8, 8)]),
    (".{2,}?\\D", "", "_ffffΣКоΣ", &[(0, 3), (3, 7), (7, 13)]),
    (
        "a(S|\0*|Р.{1}(?:Процедура\\b{2,}?|\\>){1,3}?|.sa{2,}?|)\\W ",
        "",
        ">0\r\nσééоКонецПроцедуры中ſ,ıAAA?",
        &[],
    ),
    (
        "(?:\\p{White_Space}){1}",
        "",
        "рпfoobarhёёёёBB_\u{85}\u{2028}....SSSS",
        &[(22, 24), (24, 27)],
    ),
    ("П", "i", "ПßП\t\u{85}A\r\n", &[(0, 2), (4, 6)]),
    (
        "[_\\p{Cyrillic}]+.",
        "",
        "\u{200d}\u{85}\t7-é77{[bО-",
        &[(15, 18)],
    ),
    (
        "ς{0,}[^😀\\{&&c]\\*?",
        "",
        "0foobar",
        &[(0, 1), (1, 2), (2, 3), (3, 4), (4, 5), (5, 6), (6, 7)],
    ),
    (
        ".[\\pP\r]*?ẞ+",
        "",
        "+ſſſſẞп٣ςёЁ\u{2028}é ẞп",
        &[(7, 12), (27, 31)],
    ),
    (
        "\\<\\pP|[[[ßА-Я]&&[:^alpha:]~k-s]~]Σ{0,1}",
        "",
        "РРİ\r中ß\u{2028}]",
        &[(0, 2), (2, 4), (10, 12)],
    ),
    (" [\\p{Nd}&&\\p{Lu}\\pN]{2,}?", "", "_BσfooёL", &[]),
    (
        "\0",
        "",
        "\0.ſſſB\0\0é\0",
        &[(0, 1), (9, 10), (10, 11), (13, 14)],
    ),
    (".\\p{Ll}", "", "ſı\\", &[(0, 4)]),
    ("\\pN", "", "КККРN_РKKK²", &[(21, 23)]),
    ("ё", "", "ЁЁЁёσё", &[(6, 8), (10, 12)]),
    ("\\|\\w(?:a?|\\.)\\B|A_", "m", "|foo", &[(0, 2)]),
    ("\\#.\nП|b{1,3}?", "m", "ſ foobara😀kkkk\n中ſſ 0", &[(6, 7)]),
    (".", "", "\n.é", &[(1, 2), (2, 4)]),
    (
        "[^[\\t[:cntrl:]]~~f]{1}",
        "m",
        " :_\u{200d}Оſ\rr",
        &[(0, 1), (1, 2), (2, 3), (3, 6), (6, 8), (8, 10), (11, 12)],
    ),
    (
        "a",
        "m",
        "aßКонецПроцедурыfooa\0\u{2028}ПKрİ",
        &[(0, 1), (34, 35)],
    ),
    (
        "\\b{start-half}.?",
        "",
        "s-ΣППППпппп000п}",
        &[(0, 1), (2, 4), (26, 26)],
    ),
    (
        ".",
        "mi",
        ".ККaП",
        &[(0, 1), (1, 3), (3, 5), (5, 6), (6, 8)],
    ),
    (
        "ſ+?\\{*?",
        "i",
        "😀²ЁS中b=\tfff\u{301}О\0\0\0\0\r\n",
        &[(8, 9)],
    ),
    ("中", "", "конецпроцедуры-中中ẞé.ς", &[(29, 32), (32, 35)]),
    ("σ", "", "\tσfoobar", &[(1, 3)]),
    (
        "\\*",
        "",
        "*ппп=\r\n**=*_",
        &[(0, 1), (10, 11), (11, 12), (13, 14)],
    ),
    (
        "Ё+(?:(?is:K\\.|a{0,}|\r[^İ]\t)[\\n-\\r-\\?ς].|\\w|ſ|р.{0,}О\0){0}",
        "",
        "kРР(Процедураоо中рЁb",
        &[(33, 35)],
    ),
    ("fooſ|Процедура", "m", "K中7", &[]),
    (
        "(?i:a(\r\n[A-Z]+?*a{1,}|(?m)(?-m)b))|[\\]ς[:lower:]\t]",
        "",
        "٣КонецПроцедурыaaaa[?Процедураσ",
        &[(30, 31), (31, 32), (32, 33), (33, 34)],
    ),
    (
        "\\W*.{0,2}|\\bs{0,}\\b{start-half}",
        "m",
        "s=😀sёёёΣ\\-cпfé",
        &[(0, 2), (2, 9), (9, 13), (13, 16), (16, 20), (20, 23)],
    ),
    ("٣", "", "-7ЁЁЁς", &[]),
    (
        "[^İ]",
        "i",
        "İ\0ẞẞéоſ",
        &[(2, 3), (3, 6), (6, 9), (9, 11), (11, 13), (13, 15)],
    ),
    ("\\p{isLu}", "", "П{", &[(0, 2)]),
    ("\\$K?\\b{0,}a", "m", "ПроцедураПßA\r\ncccc٣é_\tA", &[]),
    (".{1}", "m", "İk\r\n中", &[(0, 2), (2, 3), (3, 4), (5, 8)]),
    ("П*A", "m", "AAО", &[(0, 1), (1, 2)]),
    ("\\A", "", "σA😀A\u{301}ооо", &[(0, 0)]),
    (
        "\\z[^٣\\pP[:word:]]|\\A.|aaa{1,}",
        "",
        "😀ẞ\u{200d}",
        &[(0, 4)],
    ),
    ("b", "m", " σbſÉb", &[(3, 4), (8, 9)]),
    ("\\pS", "m", ".pО\\-ЁS😀İ", &[(9, 13)]),
    ("[^--\u{301}[^А-Я^[:digit:]]]", "", "k7kkaaaa-", &[(1, 2)]),
    (
        "(?:a{2,}?*?\\x{43f}{0,1}\\W)",
        "",
        "конецпроцедуры kσıfoobar(",
        &[(28, 29), (40, 41)],
    ),
    (" \\p{any}", "mi", "AAAAİa AРРSSkİß=", &[(7, 9)]),
    ("..\0?\\p{L u}", "m", ".0²Ё.}\u{85}....", &[(1, 6)]),
    ("a\\p{any}{0,1}", "", "a中", &[(0, 4)]),
    (
        "\\p{Script=Latin}\t*K|(?:aё)о",
        "mi",
        "ПППП\u{301}=\u{200d}kİkßσp",
        &[(15, 18)],
    ),
    (
        "\\p{Latin}",
        "m",
        "ПРОЦЕДУРАР} aKt",
        &[(22, 23), (23, 24), (24, 25)],
    ),
    ("BK{0,2}\u{200d}", "m", "\u{200d}Пfoobar٣٣\r", &[]),
    ("[^\\-\\p{Ll}]+?", "", "пЁΣı-", &[(2, 4), (4, 6)]),
    (
        "\u{301}",
        "",
        "-\u{301}\u{301}\u{301}",
        &[(1, 3), (3, 5), (5, 7)],
    ),
    (
        "\\b{end}+\\b{end-half}??\\S|\r{0,2}[оЁ]{0,}[^0-9--\\sа-п\\d]",
        "",
        "é",
        &[(0, 2)],
    ),
    (
        "a|О{0,}(a|a{2}ẞ)a+|^[[ \\sП&&\\s]]",
        "",
        "\u{2028}КонецПроцедуры}ПРОЦЕДУРАР-П",
        &[(0, 3)],
    ),
    (
        "\\p{ascii}",
        "",
        "٣p(Kaci",
        &[(2, 3), (3, 4), (4, 5), (5, 6), (6, 7), (7, 8)],
    ),
    ("Рß\r\n{2}中", "m", "K0ßß\u{200d}ОσРßİ\0", &[]),
    ("😀\\z", "", "😀😀😀\u{200d}Р\rО😀", &[(20, 24)]),
    (".\u{200d}^", "i", "ё中ΣBОООО^7^Ёпроцедураппп\u{200d}", &[]),
    (
        ".?|Р{0}",
        "mi",
        "---0.",
        &[(0, 1), (1, 2), (2, 3), (3, 4), (4, 5)],
    ),
    ("[α-ωＡ-Ｚ~~\\D~~о]{2}\\z", "", "\\foobar", &[(5, 7)]),
    (
        "\\|",
        "m",
        " é\u{200d}\n\\\\|рр|\t\u{301}",
        &[(9, 10), (14, 15)],
    ),
    ("\\#中?", "", "٣#b中#K", &[(2, 3), (7, 8)]),
    ("\\p{gc=Lu}{1,}", "", "\u{200d}K __", &[(3, 6)]),
    ("п{0,2}.(\\A|a)", "", "\ts)р中Оё0aa", &[(12, 14)]),
    ("\r\n{0,2}a|=\\<a", "m", "р\rİЁfoo\r\nb", &[]),
    ("О", "", "٣٣٣٣(ſßſО\u{85}", &[(15, 17)]),
    (
        "[0-9ıО]{1,}(?x:\\B||\\p{ascii}+?.){1}",
        "",
        "7٣İaΣSfookёßрk",
        &[(0, 1)],
    ),
    (
        "7",
        "m",
        "K\u{301}\u{301}\u{301}7中aaaaПроцедураё",
        &[(9, 10)],
    ),
    ("\\pL", "m", "\u{200d}a7", &[(3, 4)]),
    (".\\b{end-half}", "", "é\0", &[(0, 2), (2, 3)]),
    (
        "(A[[:^lower:]\\p{Script=Latin}]\u{2028}|bé)*?B",
        "i",
        "ё٣AПРОЦЕДУРАσσ_a\r\nb",
        &[(31, 32)],
    ),
    ("😀()", "m", "оsfoo😀\tσ=foobarfoo", &[(6, 10)]),
    (
        "[\0-\u{10ffff}A-Z]|\\z\t(?:a{1,}a{1,3}?\u{200d})",
        "m",
        "\r\r\r\r1\n",
        &[(0, 1), (1, 2), (2, 3), (3, 4), (4, 5), (5, 6)],
    ),
    (
        "\\b",
        "m",
        "\r\u{301}\tрЁß²Σ",
        &[(1, 1), (3, 3), (4, 4), (10, 10), (12, 12), (14, 14)],
    ),
    ("=", "", "Процедура___=²Ё😀", &[(21, 22)]),
    (
        "\\D",
        "m",
        "ёпрıПéО",
        &[(0, 2), (2, 4), (4, 6), (6, 8), (8, 10), (10, 12), (12, 14)],
    ),
    ("7", "", "Ё7Ёς7ſ\u{200d}aa", &[(2, 3), (7, 8)]),
    (
        "\\*{1}\r[^٣B[ё-ё\u{85}]]{1}",
        "",
        "Оbbb1i\u{307}\0Ё\u{2028}\u{2028}A\t{\u{85}",
        &[],
    ),
    (
        "(?x:)р",
        "",
        "Σ\u{2028}:K\0\u{85}中Процедура",
        &[(15, 17), (27, 29)],
    ),
    (".+?B", "", "\nsΣΣΣΣcB²²²²\rbİBK", &[(1, 12), (12, 25)]),
    ("[Σ]", "m", "=оΣ[ẞcё", &[(3, 5)]),
    (
        "(?s)",
        "i",
        "7İ\0ß",
        &[(0, 0), (1, 1), (3, 3), (4, 4), (6, 6)],
    ),
    (
        ".\\p{any}(?:(?:٣.[^[\\]--ё-ё]]|\\{²{1,3}?a)a{0,1}\u{200d}|.σ\0{0,2}s*?)",
        "m",
        "ΣςР",
        &[],
    ),
    (
        "[k-s -~\\x{43f}]",
        "",
        "\0foo4_ſ²fпc",
        &[
            (1, 2),
            (2, 3),
            (3, 4),
            (4, 5),
            (5, 6),
            (10, 11),
            (11, 13),
            (13, 14),
        ],
    ),
    (
        "\\pP",
        "",
        "О7S\u{2028}kО---😀",
        &[(10, 11), (11, 12), (12, 13)],
    ),
    ("[--s²\\p{gc=Lu}٣]{2,}?", "", "\u{200d}S", &[]),
    (
        "\t?\u{200d}",
        "",
        "\tẞ\u{200d}\tfoobar_\tſ\r\u{301}K",
        &[(4, 7)],
    ),
    (
        "П",
        "m",
        "σBЁПроцедураПſ\nПП\r",
        &[(5, 7), (23, 25), (28, 30), (30, 32)],
    ),
    ("a\r\n.|a?", "", "ё", &[(0, 0), (2, 2)]),
    (
        "[&К\\PL]",
        "",
        "KПP\t²²ıК[\n=-",
        &[
            (6, 7),
            (7, 9),
            (9, 11),
            (13, 15),
            (15, 16),
            (16, 17),
            (17, 18),
            (18, 19),
        ],
    ),
    (
        "[[^-[:upper:]ё-ёр].](?:\\DР)\\pL\\b{start}{2,}?",
        "i",
        "КОНЕЦПРОЦЕДУРЫ\u{2028}\u{2028}\r\nKtППППfooР\u{301}\u{301}\u{301}",
        &[],
    ),
    (
        "(\\zfoobar\\p{gc=Lu}{3}|[\\w]+|a+\\x41_)",
        "i",
        ")3ı\u{85}\u{2028}\tрёё\u{200d}",
        &[(1, 4), (10, 19)],
    ),
    ("😀", "i", "😀(😀ẞẞẞς", &[(0, 4), (5, 9)]),
    (
        "(?-u)a\\/\\b{start-half}",
        "",
        "bß-KKKςfooſ-\u{200d}\u{200d}\t",
        &[],
    ),
    ("[^\\[пK]+", "m", "КонецПроцедуры", &[(0, 28)]),
    ("о+?\\{{0,2}|0", "", "=0BKРО0İI-?\r\n", &[(1, 2), (8, 9)]),
    (
        "\\p{any}{2}",
        "i",
        "\r\t.KİİİΣ\u{85}ı.é",
        &[(0, 2), (2, 4), (4, 8), (8, 12), (12, 16), (16, 19)],
    ),
    ("A", "m", "Σ😀😀A", &[(10, 11)]),
    (".*|_??", "", "_²σσσσςfoobar_ẞ\rς.ẞККК ", &[(0, 37)]),
    (
        "[A-Z~~\\pP0]{0,1}",
        "",
        "\r(\u{301}\tZ~О(",
        &[(0, 0), (1, 2), (4, 4), (5, 6), (7, 7), (9, 10)],
    ),
    (
        "\\S{3}|(?P<n516>\\p{Ll}\u{2028}оa{3}|aП\\P{any}\\.{0,}|σ\\A?中|AcßK)*?\\]",
        "",
        "İ中р😀😀İA_",
        &[(0, 7), (7, 17)],
    ),
    (
        "\\[",
        "i",
        " \u{2028}\u{2028}.K[\u{301}\u{2028}-s",
        &[(9, 10)],
    ),
    ("\n", "", "\n7\u{2028}\u{301}K", &[(0, 1)]),
    (
        "\\<",
        "",
        "σSSSSı٣\u{301}\u{301}\u{301}\u{301}ff",
        &[(0, 0)],
    ),
    ("foo(?-m)[\\-\\~]{2}", "i", "ОA", &[]),
    ("\t.", "", "ééé\tр\r\r ", &[(6, 9)]),
    (
        "[--ё]",
        "",
        "\u{301}\u{301}\u{301}bЁ-Рfoobar-ОёёПроцедура-Р",
        &[(9, 10), (18, 19), (21, 23), (23, 25), (43, 44)],
    ),
    ("\n{0,}\\p{gc=Lu}", "", "g=\u{200d}Lσ{", &[(5, 6)]),
    (".\\>.", "", "\\.ß\r", &[(2, 5)]),
    (
        "[ẞ]",
        "",
        "AΣ\u{301}\u{301}ррр\r\n😀ẞ[BBBıııı\u{2028}ё\n",
        &[(19, 22)],
    ),
    (
        ".{0,2}",
        "mi",
        "ё\n\nПО2}",
        &[(0, 2), (3, 3), (4, 8), (8, 10)],
    ),
    ("(?:中|Sa)", "mi", "KBПроцедураS\n中ſ.()s٣", &[(24, 27)]),
    (
        "\\p{White_Space}{1,3}?[][^[\u{301}][:punct:][:cntrl:]А-Я]]+?",
        "",
        "\tupa-ККcЁk[ς].",
        &[(0, 2)],
    ),
    (
        "КонецПроцедуры",
        "",
        "é².КонецПроцедурыр\u{200d}",
        &[(5, 33)],
    ),
    ("\\p{Cyrillic}", "", "7ẞ7(r٣B_\0\nо", &[(13, 15)]),
    (
        "\\~^a\\p{Cyrillic}|foo",
        "mi",
        "~ёfÉofoo\u{2028}пппaaaaaп",
        &[(7, 10)],
    ),
    ("K", "", "Kσσσσ-ſſſПроцедураЁf\r\n\n\nbς", &[(0, 1)]),
    (
        "a\\b{0}",
        "i",
        "\u{301}\u{301}{S(ẞAa",
        &[(10, 11), (11, 12)],
    ),
    ("ı", "i", "Оs0ı", &[(4, 6)]),
    ("[[:upper:]]\\b{end}??Σ{3}", "", "\n(о", &[]),
    ("\\bΣ\\-", "mi", "===КонецПроцедуры", &[]),
    (".foo", "", "sk=Kf\u{2028}foooσ=", &[(5, 11)]),
    (
        "S{0,}.\\b{end-half}{2,}?",
        "",
        "eB}BΣ\n-",
        &[(1, 2), (4, 6), (7, 8)],
    ),
    ("\u{200d}", "", "_\u{200d}ßb", &[(1, 4)]),
    (".{0,2}.{0,}\\p{gc=Lu}", "i", "ΣI", &[(0, 3)]),
    (
        "\r{2,}??",
        "",
        "\0\0П\r\nſ,",
        &[
            (0, 0),
            (1, 1),
            (2, 2),
            (4, 4),
            (5, 5),
            (6, 6),
            (8, 8),
            (9, 9),
        ],
    ),
    (
        "\u{200d}|\r\na{3}.\r",
        "m",
        "}\u{2028}\u{2028}\u{301}\u{301}\u{301}0中    \u{200d}ẞẞẞ",
        &[(21, 24)],
    ),
    ("Σ", "", "\r\nо7\u{2028}KSΣfooррр", &[(10, 12)]),
    (
        "a",
        "i",
        "ООООa\taРaaaпроцедура-sfoobara",
        &[
            (8, 9),
            (10, 11),
            (13, 14),
            (14, 15),
            (15, 16),
            (40, 41),
            (42, 43),
        ],
    ),
    ("σ", "mi", "-éıΣaaaaσ", &[(5, 7), (11, 13)]),
    (
        ".?",
        "",
        "оß.k.٣",
        &[(0, 2), (2, 4), (4, 5), (5, 6), (6, 7), (7, 9)],
    ),
    ("ς", "", "=ЁЁЁЁооςЁs²\0\0\0\0Пaİς", &[(13, 15), (29, 31)]),
    ("_", "", "КонецПроцедуры-_0пп(", &[(29, 30)]),
    (
        "-??\u{200d}",
        "i",
        "\u{200d}?ß\n\u{200d}",
        &[(0, 3), (7, 10)],
    ),
    (
        "\\pM\\b{end-half}",
        "",
        "\rcП\u{301}²\u{200d}КонецПроцедуры-\\Ёıςς__",
        &[(4, 6)],
    ),
    ("(?:\\pLs{0,2}{3}п)*?", "", "😀", &[(0, 0), (4, 4)]),
    (
        "[^\\][[^пS[:^lower:]]\\/[:word:]\\x00-\\x7F][:xdigit:]Ａ-Ｚ]",
        "",
        "٣",
        &[(0, 2)],
    ),
    ("k??\0", "i", "K7\0²éıр??SK\u{85} ", &[(2, 3)]),
    ("[А-Я\\pM]", "", "FOOПроцедура[", &[(3, 5)]),
    (
        "(?:a)(?U)",
        "m",
        "Рa70aaa",
        &[(2, 3), (5, 6), (6, 7), (7, 8)],
    ),
    (
        "(?R:\\p{sc!=Cyrl}{1}||\\p{isLu}-|(a){1}(?m)-={0,1})",
        "",
        "BООbbbfoo",
        &[
            (0, 1),
            (3, 3),
            (5, 6),
            (6, 7),
            (7, 8),
            (8, 9),
            (9, 10),
            (10, 11),
        ],
    ),
    ("ё", "", "kKёКонецПроцедуры\r\r\0р😀ёA", &[(4, 6), (43, 45)]),
    (
        ".??ẞ{0}a*\\b{start-half}",
        "",
        "Процедура\r\nоſA",
        &[(0, 0), (18, 19), (20, 20)],
    ),
    ("\\p{White_Space}", "", "\tР", &[(0, 1)]),
    ("(?:aBё|²[--А-Я]*?)|7{0}.", "", "7\r", &[(0, 1), (1, 2)]),
    (
        "Ё",
        "",
        "Ёσ=(\u{2028}\r\nЁ中конецпроцедуры0k(",
        &[(0, 2), (11, 13)],
    ),
    ("ſ+?р*", "", "\u{2028}ſ___σ", &[(3, 5)]),
    (
        "\\bK{0,2}(?:.a{0}\\p{Ll}.)",
        "m",
        "ёППП\nfoobar\u{85}i\u{307}ı7\rpé\r\n\n",
        &[(9, 12), (15, 20), (23, 27)],
    ),
    (
        "\\b{start-half}[\\u043Fİ\\p{Lu}a]{0}",
        "i",
        "7\n=KK-aaaaооооA{",
        &[(0, 0), (2, 2), (3, 3), (8, 8), (22, 22)],
    ),
    ("aİ", "mi", "ΣΣaİ", &[(4, 7)]),
    ("ß", "", "AAпßAΣ", &[(4, 6)]),
    ("[ПＡ-Ｚ~~[^\\p{Lu}&&П=]]k", "m", "Kрррр^ıK\n ]", &[]),
    ("ı??a\\pP|.$ſ", "", "-.", &[]),
    (
        "S{0,1}[\\p{gc=Lu}A-Z-]",
        "",
        "i\u{307}pgI]S\u{2028}(\nЁпроцедураẞk",
        &[(5, 6), (7, 8), (13, 15), (33, 36)],
    ),
    (
        "\\P{Ll}_(?P<n667>\\b$+|A\\b{end-half}{3}k+a)\\A{2,}?|\\pL",
        "m",
        "п中Ё",
        &[(0, 2), (2, 5), (5, 7)],
    ),
    ("c", "", "c\rcFOOBARıоc\tSSSS0", &[(0, 1), (2, 3), (13, 14)]),
    (
        "(aẞ\\[|)",
        "",
        "\nb\u{200d}",
        &[(0, 0), (1, 1), (2, 2), (5, 5)],
    ),
    (
        "[^=[:punct:]]{0,}é+{0,1}",
        "m",
        "fooa²ПР^]B=ПРОЦЕДУРА",
        &[(0, 10), (11, 11), (12, 13), (14, 32)],
    ),
    (
        "[[:print:]\r--\\p{Ll}k-s]{3}",
        "",
        "B___:=о}٣l]\u{200d}\u{200d}\u{200d}\u{200d}:[\t",
        &[(0, 3), (3, 6)],
    ),
    (
        "[~](?-m:a\\*{3})о{2}\\U0001F600",
        "mi",
        "ék)\u{200d}{b____0\0о",
        &[],
    ),
    (
        "7{0,1}\\.(a.)",
        "i",
        "\u{200d}\u{200d}\u{200d}\u{200d}-ёё,.-\0,A",
        &[],
    ),
    ("a", "m", "a7", &[(0, 1)]),
    ("\\b{end}foo(?:(|ı{0,2}a)|)|A\r{1,3}?", "m", "KKK", &[]),
    (
        "\\b{start}{3}\\p{L u}",
        "m",
        "(İ-\u{301} (KПfoo}中",
        &[(1, 3), (8, 9)],
    ),
    (
        "中",
        "i",
        "b😀FOOBARςςςςs中中中中 ",
        &[(20, 23), (23, 26), (26, 29), (29, 32)],
    ),
    ("\\p{Assigned}{1,}ſ{1,3}?", "", "\u{85}😀0", &[]),
    (
        "ß{2,}?\t*\\b{start}{0}\\{",
        "",
        "_0\t\u{2028}\u{2028}\u{2028}\u{2028}σ{k{",
        &[],
    ),
    ("\0", "", "\0é\0k(о", &[(0, 1), (3, 4)]),
    ("a", "", "aSрéa\u{85}σaffff", &[(0, 1), (6, 7), (11, 12)]),
    ("ſ", "m", "ſ😀Σ\0中_Оßрı\0", &[(0, 2)]),
    (
        "(.\\b{start}.{2,}?\\pZ)*?[[:ascii:][^٣[:blank:][:graph:]]]",
        "m",
        "пsp.σо\u{2028}",
        &[(0, 2), (2, 3), (3, 4), (4, 5), (5, 7), (7, 9), (9, 12)],
    ),
    (
        "\\p{White_Space}|Процедура[\\#]",
        "",
        "\u{200d}a\\eОéFOOе\r\r\rfooО.",
        &[(15, 16), (16, 17), (17, 18)],
    ),
    (
        "\\p{Assigned}\\p{White_Space}.",
        "",
        "ẞeпk \u{200d}",
        &[(6, 11)],
    ),
    (
        "a|[#\\pM~~-]*?\n\\f{2,}?\\p{Script=Latin}",
        "mi",
        "ёЁςa}\n\n\n\nSAıC.B_",
        &[(6, 7), (13, 14)],
    ),
    (
        "σ",
        "",
        "σσσ中σ_===(ssb",
        &[(0, 2), (2, 4), (4, 6), (9, 11)],
    ),
    ("a", "m", "=a=\rA", &[(1, 2)]),
    ("ß", "m", "ßßпРİПß_000中", &[(0, 2), (2, 4), (12, 14)]),
    (
        "(?:(?:a?a|р)рß\\~)",
        "",
        "f(σσσ\u{2028}\u{2028}\u{2028}р:оaa\ts(B",
        &[],
    ),
    ("\\z", "", "ſ\u{301}zz", &[(6, 6)]),
    ("s", "m", "sẞ\nПроцедура", &[(0, 1)]),
    (
        "[\\n~~\\p{Ll}[:cntrl:]]\\b{end-half}",
        "",
        "中[ё² ς]",
        &[(4, 6), (9, 11)],
    ),
    ("\\b{start}{1,3}?Р", "", "РРРb", &[(0, 2)]),
    (".{1,}", "", "\t}Процедурар\r\nПk", &[(0, 23), (24, 27)]),
    ("^.", "", "Kb\r", &[(0, 3)]),
    ("(?-s)", "", "ёё", &[(0, 0), (2, 2), (4, 4)]),
    (
        "\\b{end-half}(?P<n114>kσ|\\p{any}|B{0})",
        "",
        "\nb.n|рО\u{301}fBКК",
        &[(0, 1), (2, 3), (4, 5), (17, 17)],
    ),
    ("_", "i", "ς==٣٣٣σёſКонецПроцедурыо_ısSо", &[(46, 47)]),
    ("\\~", "m", "Kп~ẞbFOOscЁКонецПроцедуры", &[(3, 4)]),
    ("[~=]", "m", "kО([ıfoo=cb", &[(10, 11)]),
    ("Σ", "m", "Σ\u{200d}foo²²²", &[(0, 2)]),
    (
        "\t+?\\p{ascii}Ё??{2,}?|\\p{Lu}|П",
        "",
        "00Р\n?ОΣK",
        &[(2, 4), (6, 8), (8, 10), (10, 11)],
    ),
    (
        "\\-",
        "m",
        "σßßß\u{85}-٣٣٣\u{2028}ıkkk\\\u{85}\u{301}",
        &[(10, 11)],
    ),
    ("\u{301}", "m", "\u{301}²\r\n\u{301} ẞ", &[(0, 2), (6, 8)]),
    ("σ", "i", "(σẞ中", &[(1, 3)]),
    (
        ".K(.*(?x-i)|$|.|\\b{end-half}{1,}\\p{Nd}{2,}?)??.{0,2}",
        "",
        "ſ0.1\t\t\t\t\u{200d}K\\",
        &[(9, 16)],
    ),
    (
        "[^[\\u043Fё-ё]--[^[^\\PL][:punct:]\\)~~[:space:]]]",
        "",
        "\r\n3B",
        &[(0, 1), (1, 2), (2, 3), (3, 4)],
    ),
];

/// Отвергнутые шаблоны и текст ошибки.
const ERRORS: &[(&str, &str)] = &[
    (
        "(",
        "regex parse error:\n    (\n    ^\nerror: unclosed group",
    ),
    (
        ")",
        "regex parse error:\n    )\n    ^\nerror: unopened group",
    ),
    (
        "[",
        "regex parse error:\n    [\n    ^\nerror: unclosed character class",
    ),
    (
        "a[b",
        "regex parse error:\n    a[b\n     ^\nerror: unclosed character class",
    ),
    (
        "a{2,1}",
        "regex parse error:\n    a{2,1}\n     ^^^^^\nerror: invalid repetition count range, the start must be <= the end",
    ),
    (
        "a{",
        "regex parse error:\n    a{\n     ^\nerror: unclosed counted repetition",
    ),
    (
        "*",
        "regex parse error:\n    *\n    ^\nerror: repetition operator missing expression",
    ),
    (
        "a**(",
        "regex parse error:\n    a**(\n       ^\nerror: unclosed group",
    ),
    (
        "(?i",
        "regex parse error:\n    (?i\n       ^\nerror: expected flag but got end of regex",
    ),
    (
        "(?P<a>x)(?P<a>y)",
        "regex parse error:\n    (?P<a>x)(?P<a>y)\n        ^       ^\nerror: duplicate capture group name",
    ),
    (
        "(?ii)",
        "regex parse error:\n    (?ii)\n      ^^\nerror: duplicate flag",
    ),
    (
        "(?=а)",
        "regex parse error:\n    (?=а)\n    ^^^\nerror: look-around, including look-ahead and look-behind, is not supported",
    ),
    (
        "(?<!а)",
        "regex parse error:\n    (?<!а)\n    ^^^^\nerror: look-around, including look-ahead and look-behind, is not supported",
    ),
    (
        "\\1",
        "regex parse error:\n    \\1\n    ^^\nerror: backreferences are not supported",
    ),
    (
        "\\q",
        "regex parse error:\n    \\q\n    ^^\nerror: unrecognized escape sequence",
    ),
    (
        "\\p{Foo",
        "regex parse error:\n    \\p{Foo\n          ^\nerror: incomplete escape sequence, reached end of pattern prematurely",
    ),
    (
        "(а)\\2",
        "regex parse error:\n    (а)\\2\n       ^^\nerror: backreferences are not supported",
    ),
    (
        "[я-а]",
        "regex parse error:\n    [я-а]\n     ^^^\nerror: invalid character class range, the start must be <= the end",
    ),
    (
        "а\nб(",
        "regex parse error:\n~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~\n1: а\n2: б(\n    ^\n~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~\nerror: unclosed group",
    ),
    (
        "Модуль.Метод(",
        "regex parse error:\n    Модуль.Метод(\n                ^\nerror: unclosed group",
    ),
    (
        "(?P<1>а)",
        "regex parse error:\n    (?P<1>а)\n        ^\nerror: invalid capture group character",
    ),
    (
        "\\x{110000}",
        "regex parse error:\n    \\x{110000}\n       ^^^^^^\nerror: hexadecimal literal is not a Unicode scalar value",
    ),
    (
        "a{99999999999}",
        "regex parse error:\n    a{99999999999}\n      ^^^^^^^^^^^\nerror: decimal literal invalid",
    ),
    (
        "[[:foo:]",
        "regex parse error:\n    [[:foo:]\n    ^\nerror: unclosed character class",
    ),
    (
        "(?z)а",
        "regex parse error:\n    (?z)а\n      ^\nerror: unrecognized flag",
    ),
    (
        "+а",
        "regex parse error:\n    +а\n    ^\nerror: repetition operator missing expression",
    ),
    (
        "а|*",
        "regex parse error:\n    а|*\n      ^\nerror: repetition operator missing expression",
    ),
    (
        "\\",
        "regex parse error:\n    \\\n    ^\nerror: incomplete escape sequence, reached end of pattern prematurely",
    ),
    (
        "7{999999999}",
        "Compiled regex exceeds size limit of 10485760 bytes.",
    ),
    (
        "a(?-u)\\pfoo",
        "regex parse error:\n    a(?-u)\\pfoo\n          ^^^\nerror: Unicode not allowed here",
    ),
    (
        "\\8",
        "regex parse error:\n    \\8\n    ^^\nerror: backreferences are not supported",
    ),
    (
        "(?-)",
        "regex parse error:\n    (?-)\n      ^\nerror: dangling flag negation operator",
    ),
    (
        "a{9999999999}",
        "regex parse error:\n    a{9999999999}\n      ^^^^^^^^^^\nerror: decimal literal invalid",
    ),
    (
        "(?P<a>B&&(?<a>x)",
        "regex parse error:\n    (?P<a>B&&(?<a>x)\n        ^       ^\nerror: duplicate capture group name",
    ),
    (
        "(?ii",
        "regex parse error:\n    (?ii\n      ^^\nerror: duplicate flag",
    ),
    (
        ".(?P<>",
        "regex parse error:\n    .(?P<>\n         ^\nerror: empty capture group name",
    ),
    (
        "(?--",
        "regex parse error:\n    (?--\n      ^^\nerror: flag negation operator repeated",
    ),
    (
        "\\b{",
        "regex parse error:\n    \\b{\n    ^^^\nerror: found either the beginning of a special word boundary or a bounded repetition on a \\b with an opening brace, but no closing brace",
    ),
    (
        "\\x{}",
        "regex parse error:\n    \\x{}\n      ^^\nerror: hexadecimal literal empty",
    ),
    (
        "\\uD800",
        "regex parse error:\n    \\uD800\n      ^^^^\nerror: hexadecimal literal is not a Unicode scalar value",
    ),
    (
        "\\p\\",
        "regex parse error:\n    \\p\\\n      ^\nerror: invalid Unicode character class",
    ),
    (
        "(?<\\",
        "regex parse error:\n    (?<\\\n       ^\nerror: invalid capture group character",
    ),
    (
        "[a-A",
        "regex parse error:\n    [a-A\n     ^^^\nerror: invalid character class range, the start must be <= the end",
    ),
    (
        "[\\A1,}",
        "regex parse error:\n    [\\A1,}\n     ^^\nerror: invalid escape sequence found in character class",
    ),
    (
        "\\xZ",
        "regex parse error:\n    \\xZ\n      ^\nerror: invalid hexadecimal digit",
    ),
    (
        "[\\w-a",
        "regex parse error:\n    [\\w-a\n     ^^\nerror: invalid range boundary, must be a literal",
    ),
    (
        "${2,1}",
        "regex parse error:\n    ${2,1}\n     ^^^^^\nerror: invalid repetition count range, the start must be <= the end",
    ),
    (
        "(?=a",
        "regex parse error:\n    (?=a\n    ^^^\nerror: look-around, including look-ahead and look-behind, is not supported",
    ),
    (
        "(?-u)1,3}?.\\<{3}",
        "regex parse error:\n    (?-u)1,3}?.\\<{3}\n              ^\nerror: pattern can match invalid UTF-8",
    ),
    (
        "\n{}",
        "regex parse error:\n~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~\n1: \n2: {}\n    ^\n~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~\nerror: repetition quantifier expects a valid decimal",
    ),
    (
        "\\b{k",
        "regex parse error:\n    \\b{k\n      ^^\nerror: special word boundary assertion is either unclosed or contains an invalid character",
    ),
    (
        "(?<",
        "regex parse error:\n    (?<\n       ^\nerror: unclosed capture group name",
    ),
    (
        "s{",
        "regex parse error:\n    s{\n     ^\nerror: unclosed counted repetition",
    ),
    (
        "\\L",
        "regex parse error:\n    \\L\n    ^^\nerror: unrecognized escape sequence",
    ),
    (
        "(?.",
        "regex parse error:\n    (?.\n      ^\nerror: unrecognized flag",
    ),
    (
        "\\b{e}",
        "regex parse error:\n    \\b{e}\n       ^\nerror: unrecognized special word boundary assertion, valid choices are: start, end, start-half or end-half",
    ),
];
