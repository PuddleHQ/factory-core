//! Which characters a text of a run can have where the core puts it in a line of
//! its own. The page and the schema of the drafter ask for the same
//! (`fc-core`, `convert/drafter.rs`).

/// A control character, or one that ends a line for some reader or changes the
/// direction of the text on a screen.
pub(crate) fn is_control(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        )
}

/// Whether a person sees `c`. Besides spaces and control characters nobody sees
/// Unicode's `Default_Ignorable_Code_Point`. A text can have those, since emoji
/// are built with some, but it needs another character too.
pub(crate) fn is_visible(c: char) -> bool {
    !(is_control(c)
        || c.is_whitespace()
        || matches!(
            c,
            '\u{ad}'
                | '\u{34f}'
                | '\u{115f}'..='\u{1160}'
                | '\u{17b4}'..='\u{17b5}'
                | '\u{180b}'..='\u{180f}'
                | '\u{200b}'..='\u{200d}'
                | '\u{2060}'..='\u{206f}'
                | '\u{3164}'
                | '\u{fe00}'..='\u{fe0f}'
                | '\u{feff}'
                | '\u{ffa0}'
                | '\u{fff0}'..='\u{fff8}'
                | '\u{1bca0}'..='\u{1bca3}'
                | '\u{1d173}'..='\u{1d17a}'
                | '\u{e0000}'..='\u{e0fff}'
        ))
}
