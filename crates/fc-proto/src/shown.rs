//! How a text of somebody else stands on the screen of a person, in the terminal and
//! on the page.

/// The text with what a person would not see escaped.
#[must_use]
pub fn escaped(line: &str) -> String {
    let mut out = String::new();
    for c in line.chars() {
        if is_unseen(c) {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    out
}

/// Whether a person at a screen cannot see `c` for what it is: a control
/// character, a space other than the ASCII one, a line separator, or one of
/// Unicode's `Default_Ignorable_Code_Point`, which are shown as nothing. Those
/// hold the characters that change the direction of text. The set has no
/// exception for U+200D and U+FE0F, which build emoji: a row of them is a
/// text that a model reads and a person does not see.
fn is_unseen(c: char) -> bool {
    c.is_control()
        || (c.is_whitespace() && c != ' ')
        || matches!(
            c,
            '\u{ad}'
                | '\u{34f}'
                | '\u{61c}'
                | '\u{115f}'..='\u{1160}'
                | '\u{17b4}'..='\u{17b5}'
                | '\u{180b}'..='\u{180f}'
                | '\u{200b}'..='\u{200f}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{3164}'
                | '\u{fe00}'..='\u{fe0f}'
                | '\u{feff}'
                | '\u{ffa0}'
                | '\u{fff0}'..='\u{fff8}'
                | '\u{1bca0}'..='\u{1bca3}'
                | '\u{1d173}'..='\u{1d17a}'
                | '\u{e0000}'..='\u{e0fff}'
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_person_would_not_see_is_escaped_and_the_rest_stays() {
        let plain = "Größe: 5 €, \"日本\" \u{1f600}";
        assert_eq!(escaped(plain), plain);
        assert_eq!(
            escaped("a\tb\n\u{a0}\u{202e}\u{200d}\u{2028}"),
            r"a\tb\n\u{a0}\u{202e}\u{200d}\u{2028}"
        );
    }
}
