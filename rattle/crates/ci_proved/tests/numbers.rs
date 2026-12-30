use ci_proved::{line_at, line_starts, put_number, put_text, take_digits, take_number, take_text};

fn written(value: u64) -> Vec<u8> {
    let mut out = vec![7];
    put_number(&mut out, value);
    out
}

#[test]
fn known_bytes() {
    assert_eq!(written(0), [7, 0]);
    assert_eq!(written(127), [7, 127]);
    assert_eq!(written(128), [7, 128, 1]);
    assert_eq!(written(300), [7, 172, 2]);
    assert_eq!(written(u64::MAX).len(), 11);
}

#[test]
fn reads_what_was_written() {
    let mut value = 1u64;
    for step in 0..2000u64 {
        for near in [value - 1, value, value ^ step] {
            let mut bytes = written(near);
            let end = bytes.len();
            bytes.extend_from_slice(&[255, 0]);
            assert_eq!(take_number(&bytes, 1), Some((near, end)));
        }
        value = value.wrapping_mul(3).wrapping_add(step) | 1;
    }
}

#[test]
fn refuses_cut_and_large() {
    let bytes = written(u64::MAX);
    for end in 1..bytes.len() {
        assert_eq!(take_number(&bytes[..end], 1), None);
    }
    // Одиннадцатый байт и лишние биты в десятом.
    assert_eq!(take_number(&[255; 20], 0), None);
    let mut large = vec![255u8; 9];
    large.push(2);
    assert_eq!(take_number(&large, 0), None);
    assert_eq!(take_number(&[1], 5), None);
}

#[test]
fn line_numbers() {
    let mut source = Vec::new();
    let mut state = 7u64;
    for _ in 0..3000 {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        source.push(if (state >> 33) % 5 == 0 { b'\n' } else { b'x' });
    }
    let starts = line_starts(&source);
    let mut line = 1;
    for (offset, &byte) in source.iter().enumerate() {
        assert_eq!(line_at(&starts, offset), line);
        if byte == b'\n' {
            line += 1;
        }
    }
    assert_eq!(line_at(&starts, source.len() + 9), line);
    assert_eq!(line_starts(b""), [0]);
}

#[test]
fn json_text() {
    let mut out = String::from("x");
    put_text(&mut out, "а\"б\\\n\r\t\u{8}\u{c}\u{0}\u{1f} /\u{7f}я");
    assert_eq!(out, "x\"а\\\"б\\\\\\n\\r\\t\\b\\f\\u0000\\u001f /\u{7f}я\"");
    let mut out = String::new();
    put_text(&mut out, "");
    assert_eq!(out, "\"\"");
}

#[test]
fn json_text_is_read_back() {
    for text in [
        "",
        "а\"б\\\n\r\t\u{8}\u{c}\u{0}\u{1f} /\u{7f}я",
        "😀\u{ffff}\u{10ffff}",
    ] {
        let mut out = String::from("я");
        put_text(&mut out, text);
        assert_eq!(take_text(&out, 3), Ok((text.to_string(), out.len())));
    }
}

#[test]
fn json_text_written_by_others() {
    let read = |text: &str| take_text(text, 0);
    let good = "\\/\\u0041\\u00e9\\uD83D\\ude00я\\u001F\" хвост";
    assert_eq!(
        read(good),
        Ok(("/Aé😀я\u{1f}".to_string(), good.len() - 11))
    );
    assert_eq!(read("a\nb\"").unwrap_err().1, 1);
    for bad in [
        "",
        "a",
        "\\",
        "\\x\"",
        "\\u12",
        "\\u12g4\"",
        "\\uD83D\"",
        "\\uD83D\\n\"",
        "\\uDE00\"",
        "\\uD83D\\u0041\"",
    ] {
        assert!(read(bad).is_err(), "{bad}");
    }
    assert!(take_text("я\"", 1).is_err());
    assert!(take_text("\"", 5).is_err());
}

#[test]
fn digits_are_read_until_they_end() {
    assert_eq!(take_digits(b"120;x", 0, 10), Some((120, 3)));
    assert_eq!(take_digits(b"1aF;x", 0, 16), Some((431, 3)));
    assert_eq!(take_digits(b"1aF;x", 1, 10), Some((0, 1)));
    assert_eq!(take_digits(b"", 5, 10), Some((0, 5)));
    let largest = u64::MAX.to_string();
    assert_eq!(take_digits(largest.as_bytes(), 0, 10), Some((u64::MAX, 20)));
    assert_eq!(take_digits(b"18446744073709551616", 0, 10), None);
    assert_eq!(
        take_digits(b"ffffffffffffffff", 0, 16),
        Some((u64::MAX, 16))
    );
    assert_eq!(take_digits(b"10000000000000000", 0, 16), None);
}
