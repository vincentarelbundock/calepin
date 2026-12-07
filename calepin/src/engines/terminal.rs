//! Turn text an engine wrote for a terminal into plain document text.
//!
//! Programs print colour codes, progress bars, and other terminal control
//! sequences on the assumption that a terminal will interpret them. A document
//! is not a terminal: left in, the escape character shows up as junk in a PDF
//! and Typst refuses to write it into HTML at all (issue #137). This applies
//! what a terminal would do with the cursor (`\r` returns to the start of the
//! line, backspace steps back one column) and drops every escape sequence and
//! remaining control character, keeping only `\n` and `\t`.

use std::borrow::Cow;

const ESC: char = '\u{1b}';
const BEL: char = '\u{07}';
/// The 8-bit form of `ESC [` that opens a control sequence.
const C1_CSI: char = '\u{9b}';
/// The 8-bit form of `ESC ]` that opens an operating system command.
const C1_OSC: char = '\u{9d}';
/// The 8-bit string terminator, the form of `ESC \`.
const C1_ST: char = '\u{9c}';

/// Text with terminal control removed. Borrows when there is nothing to remove,
/// which is the common case.
pub fn plain_text(text: &str) -> Cow<'_, str> {
    if !text.chars().any(is_control) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut line = Line::default();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\n' => {
                line.finish_into(&mut out);
                out.push('\n');
            }
            // `\r\n` is a line ending, not a return to overwrite the line.
            '\r' if chars.peek() == Some(&'\n') => {}
            '\r' => line.cursor = 0,
            '\u{08}' => line.cursor = line.cursor.saturating_sub(1),
            '\t' => line.put('\t'),
            ESC => skip_escape(&mut chars),
            C1_CSI => skip_control_sequence(&mut chars),
            C1_OSC | '\u{90}' | '\u{98}' | '\u{9e}' | '\u{9f}' => skip_string(&mut chars),
            ch if is_control(ch) => {}
            ch => line.put(ch),
        }
    }
    line.finish_into(&mut out);
    Cow::Owned(out)
}

fn is_control(ch: char) -> bool {
    (ch.is_control() && ch != '\n' && ch != '\t') || ch == ESC
}

/// One output line as a terminal would hold it: writing at the cursor replaces
/// what is already there.
#[derive(Default)]
struct Line {
    chars: Vec<char>,
    cursor: usize,
}

impl Line {
    fn put(&mut self, ch: char) {
        if self.cursor < self.chars.len() {
            self.chars[self.cursor] = ch;
        } else {
            self.chars.push(ch);
        }
        self.cursor += 1;
    }

    fn finish_into(&mut self, out: &mut String) {
        out.extend(self.chars.drain(..));
        self.cursor = 0;
    }
}

type Chars<'a> = std::iter::Peekable<std::str::Chars<'a>>;

/// After `ESC`: the sequence it opens (ECMA-48).
fn skip_escape(chars: &mut Chars<'_>) {
    match chars.peek().copied() {
        Some('[') => {
            chars.next();
            skip_control_sequence(chars);
        }
        // Operating system command (titles, hyperlinks), device control
        // string, and the other string-carrying sequences run to a terminator.
        Some(']' | 'P' | 'X' | '^' | '_') => {
            chars.next();
            skip_string(chars);
        }
        // Any other escape: intermediate bytes, then one final byte.
        Some(_) => {
            while chars
                .next_if(|ch| ('\u{20}'..='\u{2f}').contains(ch))
                .is_some()
            {}
            chars.next_if(|ch| ('\u{30}'..='\u{7e}').contains(ch));
        }
        None => {}
    }
}

/// A control sequence (colours, cursor movement, erasing): parameter bytes,
/// intermediate bytes, then one final byte.
fn skip_control_sequence(chars: &mut Chars<'_>) {
    while chars
        .next_if(|ch| ('\u{30}'..='\u{3f}').contains(ch))
        .is_some()
    {}
    while chars
        .next_if(|ch| ('\u{20}'..='\u{2f}').contains(ch))
        .is_some()
    {}
    chars.next_if(|ch| ('\u{40}'..='\u{7e}').contains(ch));
}

/// A string sequence, ended by `BEL`, `ESC \`, or the 8-bit terminator. The
/// visible text of a hyperlink sits between two such sequences, so it stays.
fn skip_string(chars: &mut Chars<'_>) {
    while let Some(ch) = chars.next() {
        match ch {
            BEL | C1_ST => return,
            ESC => {
                chars.next_if_eq(&'\\');
                return;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::plain_text;

    #[test]
    fn leaves_ordinary_text_untouched() {
        let text = "Résumé:\tdone\nnext line\n";
        assert_eq!(plain_text(text), text);
    }

    #[test]
    fn drops_colour_codes_and_keeps_the_words() {
        let text = "\u{1b}[1m\u{1b}[91mError:\u{1b}[0m Something went wrong.";
        assert_eq!(plain_text(text), "Error: Something went wrong.");
    }

    #[test]
    fn drops_cursor_and_erase_sequences() {
        assert_eq!(plain_text("\u{1b}[2K\u{1b}[1Gready\u{1b}[?25h"), "ready");
    }

    #[test]
    fn keeps_hyperlink_text_and_drops_its_target() {
        let text = "see \u{1b}]8;;https://example.org\u{1b}\\the docs\u{1b}]8;;\u{7}.";
        assert_eq!(plain_text(text), "see the docs.");
    }

    #[test]
    fn carriage_return_overwrites_the_line_like_a_terminal() {
        let text = "progress  10%\rprogress 100%\ndone";
        assert_eq!(plain_text(text), "progress 100%\ndone");
        // A shorter rewrite leaves the tail of the longer line, as on screen.
        assert_eq!(plain_text("abcdef\rXY"), "XYcdef");
    }

    #[test]
    fn crlf_is_a_line_ending() {
        assert_eq!(plain_text("one\r\ntwo\r\n"), "one\ntwo\n");
    }

    #[test]
    fn backspace_steps_back_one_column() {
        assert_eq!(plain_text("cat\u{8}r"), "car");
    }

    #[test]
    fn leaves_no_control_characters_behind() {
        let text = "a\u{7}b\u{0}c\u{1b}\u{9b}31md\u{7f}e\u{1b}";
        let cleaned = plain_text(text);
        assert_eq!(cleaned, "abcde");
        assert!(!cleaned.chars().any(|ch| ch.is_control()));
    }
}
