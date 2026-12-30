//! Обязательные куски слов.

use ci_match::needed;

/// Куски строками: варианты места — в скобках.
fn shown(pattern: &str) -> Vec<String> {
    let mut out = Vec::new();
    for piece in needed(pattern, true, false) {
        let mut text = String::new();
        for place in piece {
            if place.len() == 1 {
                text.push(place[0]);
            } else {
                text.push('[');
                text.extend(place);
                text.push(']');
            }
        }
        out.push(text);
    }
    out
}

#[test]
fn the_longest_piece_is_taken() {
    assert_eq!(shown("Процедура"), ["Процедура"]);
    assert_eq!(shown(r"ВЫБРАТЬ\s+РАЗРЕШЕННЫЕ"), ["РАЗРЕШЕННЫЕ"]);
    assert_eq!(shown(r"^\s*Функция\b.*Экспорт$"), ["Функция"]);
    assert_eq!(shown("get_user_name"), ["user"]);
    assert_eq!(shown("аб(в(?:г)д)е"), ["абвгде"]);
    assert_eq!(shown(r"abc\bd"), ["abcd"]);
    assert_eq!(shown("ab(cd)?ef"), ["ab"]);
    assert_eq!(shown("(abcd)+e"), ["abcd"]);
    assert_eq!(shown("(abcd){0,3}e"), ["e"]);
    assert_eq!(shown("x[ab]y"), ["x[ab]y"]);
    assert_eq!(shown("x[a-z]yz"), ["yz"]);
    assert_eq!(shown("(?i)aя"), ["[Aa][Яя]"]);
}

#[test]
fn any_of_the_alternatives() {
    assert_eq!(shown("один|двадцать"), ["один", "двадцать"]);
    assert_eq!(shown("Общее(один|двадцать)"), ["Общее"]);
    assert_eq!(shown("О(один|двадцать)"), ["один", "двадцать"]);
    assert_eq!(shown("(?:один|)"), Vec::<String>::new());
    assert_eq!(shown(r"один|\d+"), Vec::<String>::new());
    assert_eq!(shown("(один|двадцать)+"), ["один", "двадцать"]);
}

#[test]
fn nothing_is_required() {
    for pattern in ["", ".*", r"\w+", "a*", "[a-z]{8}", r"\(\)", "(", "[^x]"] {
        assert_eq!(shown(pattern), Vec::<String>::new(), "{pattern}");
    }
}
