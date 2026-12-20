//! Tokenizer for text CIF (STAR) syntax, as used by mmCIF files.

use crate::document::{MASK_NOT_APPLICABLE, MASK_UNKNOWN};

/// A token of text CIF. Values borrow from the input.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Token<'a> {
    /// `data_NAME`: the start of a data block, with its header.
    Data(&'a str),
    /// `loop_`.
    Loop,
    /// A tag such as `_atom_site.Cartn_x`, including the leading underscore.
    Tag(&'a str),
    /// A value: unquoted, quoted (without the quotes), or a `;` text field.
    Value(&'a str),
    /// An unquoted `.` or `?`: a missing value, as a mask value.
    Missing(u8),
    /// `save_`, `global_`, or `stop_`, which mmCIF data files don't use.
    Unsupported(&'a str),
}

/// Splits text CIF into tokens. Cloning a lexer saves its position.
#[derive(Debug, Clone)]
pub(crate) struct Lexer<'a> {
    text: &'a str,
    pos: usize,
    line: usize,
}

impl<'a> Lexer<'a> {
    pub(crate) fn new(text: &'a str) -> Self {
        Lexer {
            text,
            pos: 0,
            line: 1,
        }
    }

    /// Line number (from 1) of the next token, or of the end of input.
    pub(crate) fn line(&self) -> usize {
        self.line
    }

    /// Skip whitespace and comments. Returns false at the end of input.
    fn skip_space(&mut self) -> bool {
        let bytes = self.text.as_bytes();
        while let Some(&b) = bytes.get(self.pos) {
            match b {
                b'\n' => {
                    self.line += 1;
                    self.pos += 1;
                }
                b' ' | b'\t' | b'\r' => self.pos += 1,
                b'#' => {
                    self.pos = self.text[self.pos..]
                        .find('\n')
                        .map_or(self.text.len(), |i| self.pos + i);
                }
                _ => return true,
            }
        }
        false
    }

    /// The next token, `None` at the end of input.
    pub(crate) fn next_token(&mut self) -> anyhow::Result<Option<Token<'a>>> {
        if !self.skip_space() {
            return Ok(None);
        }
        let bytes = self.text.as_bytes();
        let start = self.pos;
        let at_line_start = start == 0 || bytes[start - 1] == b'\n';
        match bytes[start] {
            b';' if at_line_start => self.text_field().map(Some),
            quote @ (b'\'' | b'"') => self.quoted(quote).map(Some),
            _ => {
                let end = bytes[start..]
                    .iter()
                    .position(|&b| is_space(b))
                    .map_or(bytes.len(), |i| start + i);
                self.pos = end;
                Ok(Some(classify(&self.text[start..end])))
            }
        }
    }

    /// A `;` text field: everything after the opening `;` up to the newline before
    /// the next line that starts with `;`.
    fn text_field(&mut self) -> anyhow::Result<Token<'a>> {
        let start = self.pos + 1;
        let Some(offset) = self.text[start..].find("\n;") else {
            anyhow::bail!(
                "line {}: text field starting with ';' is never closed",
                self.line
            );
        };
        let end = start + offset;
        let value = &self.text[start..end];
        self.line += value.matches('\n').count() + 1;
        self.pos = end + 2;
        Ok(Token::Value(value.strip_suffix('\r').unwrap_or(value)))
    }

    /// A quoted value. The closing quote must be followed by whitespace or the end
    /// of input, so `'O'Neil'` is the value `O'Neil`.
    fn quoted(&mut self, quote: u8) -> anyhow::Result<Token<'a>> {
        let bytes = self.text.as_bytes();
        let start = self.pos + 1;
        let mut i = start;
        while i < bytes.len() {
            match bytes[i] {
                b'\n' => break,
                b if b == quote && bytes.get(i + 1).is_none_or(|&next| is_space(next)) => {
                    self.pos = i + 1;
                    return Ok(Token::Value(&self.text[start..i]));
                }
                _ => i += 1,
            }
        }
        anyhow::bail!(
            "line {}: quoted value is not closed on the same line",
            self.line
        )
    }
}

/// CIF whitespace: space, tab, and line breaks. Unlike `u8::is_ascii_whitespace`,
/// form feed is not whitespace, so every place that ends a token agrees with
/// [`Lexer::skip_space`] about where the next one starts.
fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r')
}

fn classify(word: &str) -> Token<'_> {
    if word.starts_with('_') {
        return Token::Tag(word);
    }
    match word {
        "." => return Token::Missing(MASK_NOT_APPLICABLE),
        "?" => return Token::Missing(MASK_UNKNOWN),
        _ => {}
    }
    let lower_prefix = |n: usize| word.get(..n).map(str::to_ascii_lowercase);
    if word.eq_ignore_ascii_case("loop_") {
        Token::Loop
    } else if lower_prefix(5).as_deref() == Some("data_") {
        Token::Data(&word[5..])
    } else if lower_prefix(5).as_deref() == Some("save_")
        || word.eq_ignore_ascii_case("global_")
        || word.eq_ignore_ascii_case("stop_")
    {
        Token::Unsupported(word)
    } else {
        Token::Value(word)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(text: &str) -> Vec<Token<'_>> {
        let mut lexer = Lexer::new(text);
        let mut out = Vec::new();
        while let Some(token) = lexer.next_token().unwrap() {
            out.push(token);
        }
        out
    }

    #[test]
    fn form_feed_is_part_of_a_word() {
        // Found by fuzzing: form feed used to end a word without being skipped as
        // whitespace, so the lexer returned empty values forever.
        assert_eq!(
            tokens("_a.b x\x0cy\n_a.c 'q'\x0c'"),
            vec![
                Token::Tag("_a.b"),
                Token::Value("x\x0cy"),
                Token::Tag("_a.c"),
                Token::Value("q'\x0c"),
            ]
        );
        assert_eq!(tokens("\x0c"), vec![Token::Value("\x0c")]);
    }

    #[test]
    fn splits_cif_syntax() {
        let text = "data_1ABC\n# comment\n_cell.length_a 10.5 # trailing\nloop_\n_x.a\n_x.b\n1 'two words'\n. ?\n\"it's\" 'O'Neil'\n";
        assert_eq!(
            tokens(text),
            [
                Token::Data("1ABC"),
                Token::Tag("_cell.length_a"),
                Token::Value("10.5"),
                Token::Loop,
                Token::Tag("_x.a"),
                Token::Tag("_x.b"),
                Token::Value("1"),
                Token::Value("two words"),
                Token::Missing(MASK_NOT_APPLICABLE),
                Token::Missing(MASK_UNKNOWN),
                Token::Value("it's"),
                Token::Value("O'Neil"),
            ]
        );
    }

    #[test]
    fn quoted_dot_is_a_value() {
        assert_eq!(tokens("'.' \"?\""), [Token::Value("."), Token::Value("?")]);
    }

    #[test]
    fn text_fields() {
        let text = "_a.b\n;first line\n  second; line\n;\n_a.c\n;\n;\n";
        assert_eq!(
            tokens(text),
            [
                Token::Tag("_a.b"),
                Token::Value("first line\n  second; line"),
                Token::Tag("_a.c"),
                Token::Value(""),
            ]
        );
        // A ';' that is not at the start of a line is an ordinary character.
        assert_eq!(tokens("a;b ;c"), [Token::Value("a;b"), Token::Value(";c")]);
        // CRLF line endings.
        assert_eq!(tokens("_a.b\r\n;x\r\n;\r\n")[1], Token::Value("x"));
    }

    #[test]
    fn reserved_words_ignore_case() {
        assert_eq!(
            tokens("DATA_x LOOP_ Save_frame"),
            [
                Token::Data("x"),
                Token::Loop,
                Token::Unsupported("Save_frame")
            ]
        );
    }

    #[test]
    fn line_numbers_and_errors() {
        let mut lexer = Lexer::new("a\n;x\ny\n;\nb");
        lexer.next_token().unwrap();
        lexer.next_token().unwrap();
        lexer.next_token().unwrap();
        assert_eq!(lexer.line(), 5);
        assert!(Lexer::new("'open\n'").next_token().is_err());
        assert!(Lexer::new(";never closed").next_token().is_err());
    }
}
