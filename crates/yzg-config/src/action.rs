//! Aktionen und ihre Argumente, inklusive quoting-sicherer Tokenisierung.

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
    pub name: String,
    pub args: Vec<String>,
    /// Unverarbeitete run-Zeile (wie in der Config geschrieben).
    /// Notwendig für `spawn`: Die Tokenisierung entquott Argumente,
    /// aber die Shell braucht das Original (Quote, `$VARS`, …) 1:1.
    pub raw: String,
}

impl Action {
    pub fn parse(input: &str) -> Result<Self, ActionParseError> {
        let tokens = tokenize(input)?;
        let mut tokens = tokens.into_iter();
        let name = tokens.next().ok_or(ActionParseError::Empty)?;
        Ok(Self {
            name,
            args: tokens.collect(),
            raw: input.trim().to_string(),
        })
    }

    pub fn display(&self) -> String {
        let mut out = self.name.clone();
        for arg in &self.args {
            out.push(' ');
            if arg.is_empty()
                || arg
                    .chars()
                    .any(|c| c.is_whitespace() || c == '"' || c == '\\')
            {
                out.push('"');
                for c in arg.chars() {
                    match c {
                        '"' | '\\' => {
                            out.push('\\');
                            out.push(c);
                        }
                        _ => out.push(c),
                    }
                }
                out.push('"');
            } else {
                out.push_str(arg);
            }
        }
        out
    }
}

impl fmt::Display for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.display())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ActionParseError {
    #[error("empty action")]
    Empty,
    #[error("unterminated quote")]
    UnterminatedQuote,
    #[error("trailing escape")]
    TrailingEscape,
}

fn tokenize(input: &str) -> Result<Vec<String>, ActionParseError> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum State {
        Outside,
        Single,
        Double,
    }

    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut has_token = false;
    let mut state = State::Outside;
    let mut chars = input.chars();

    while let Some(c) = chars.next() {
        match state {
            State::Outside => match c {
                c if c.is_whitespace() => {
                    if has_token {
                        tokens.push(std::mem::take(&mut current));
                        has_token = false;
                    }
                }
                '\'' => {
                    state = State::Single;
                    has_token = true;
                }
                '"' => {
                    state = State::Double;
                    has_token = true;
                }
                '\\' => {
                    let next = chars.next().ok_or(ActionParseError::TrailingEscape)?;
                    current.push(next);
                    has_token = true;
                }
                _ => {
                    current.push(c);
                    has_token = true;
                }
            },
            State::Single => {
                if c == '\'' {
                    state = State::Outside;
                } else {
                    current.push(c);
                }
            }
            State::Double => {
                if c == '"' {
                    state = State::Outside;
                } else if c == '\\' {
                    let next = chars.next().ok_or(ActionParseError::TrailingEscape)?;
                    current.push(next);
                    has_token = true;
                } else {
                    current.push(c);
                    has_token = true;
                }
            }
        }
    }

    if state != State::Outside {
        return Err(ActionParseError::UnterminatedQuote);
    }
    if has_token {
        tokens.push(current);
    }

    Ok(tokens)
}
