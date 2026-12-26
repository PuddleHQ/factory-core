//! The codes in a line that a terminal does not show: colours, titles and links. One can
//! stand in the middle of a name, and what looks like one can be a part of a secret.

const ESC: u8 = 0x1b;
const BEL: u8 = 0x07;

/// The length of the code, or of the other character that nobody sees, at the start of
/// `text`. A code ends with its line. One without its end goes up to the next code.
pub fn length(text: &[u8]) -> Option<usize> {
    let up_to = |text: &[u8], is_end: &dyn Fn(u8) -> bool| {
        let is_more = |b: &&u8| !matches!(**b, ESC | b'\n') && !is_end(**b);
        text.iter().take_while(is_more).count()
    };
    let is_last = |b: u8| (b'@'..=b'~').contains(&b);
    match text {
        [b'\t' | b'\n', ..] => None,
        [ESC, b'[', code @ ..] | [0xc2, 0x9b, code @ ..] => {
            let length = up_to(code, &is_last);
            let has_last = code.get(length).is_some_and(|b| is_last(*b));
            Some(2 + length + usize::from(has_last))
        }
        // What ends it is a code of its own.
        [ESC, b']', code @ ..] | [0xc2, 0x9d, code @ ..] => Some(2 + up_to(code, &|b| b == BEL)),
        // The set of characters.
        [ESC, b'(' | b')', b' '..=b'~', ..] => Some(3),
        [ESC, b'\\', ..] | [0xc2, 0x80..=0x9f, ..] => Some(2),
        [b, ..] if b.is_ascii_control() => Some(1),
        _ => None,
    }
}

/// `line` as a terminal shows it.
pub fn plain(line: &str) -> String {
    let (mut rest, mut shown) = (line.as_bytes(), Vec::new());
    while let [b, after @ ..] = rest {
        rest = if let Some(length) = length(rest) {
            rest.get(length..).unwrap_or_default()
        } else {
            shown.push(*b);
            after
        };
    }
    String::from_utf8_lossy(&shown).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_as_a_terminal_shows_it() {
        for (line, shown) in [
            ("a\tb\r\0\x7f", "a\tb"),
            ("\x1b[1;31mred\x1b[0m é", "red é"),
            ("\x1b[@a\x1b[2~b\x1b[3 qc", "abc"),
            ("\u{9b}1mbold\u{85}", "bold"),
            ("a\x1b(Bb\x1b)0c\x1b( d\x1b(~e", "abcde"),
            ("a\x1b(éb\x1bcd\x1b\\e", "a(ébcde"),
            ("\x1b]0;a title\x07b", "b"),
            ("\x1b]8;;http://a\x1b\\link\x1b]8;;\x1b\\ b", "link b"),
            ("\u{9d}0;a title\x07b", "b"),
            // Without its end.
            ("a\x1b[12", "a"),
            ("a\x1b[1\x1b[0mb", "ab"),
            ("a\x1b]0;b\x1b[0mc", "ac"),
            ("a\x1b", "a"),
            ("a\x1b(", "a("),
        ] {
            assert_eq!(plain(line), shown, "{line:?}");
        }
    }

    #[test]
    fn a_code_ends_with_its_line() {
        assert_eq!(length(b"\x1b[1\nab"), Some(3));
        assert_eq!(length(b"\x1b]0;a\nab"), Some(5));
        assert_eq!(length(b"\nab"), None);
    }
}
