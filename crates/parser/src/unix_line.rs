//! Byte-preserving shell words. No expansion or evaluation. Interpolated
//! fields stay visible, while syntax whose boundaries are uncertain fails closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialect {
    Bash,
    Zsh,
    Fish,
}

#[derive(Debug)]
pub struct Word<'a> {
    pub start: usize,
    pub raw: &'a str,
    pub value: String,
    pub literal: bool,
    pub operator: bool,
}

pub fn words(line: &str, dialect: Dialect) -> Option<Vec<Word<'_>>> {
    let mut result = Vec::new();
    let mut it = line.char_indices().peekable();
    while let Some(&(start, c)) = it.peek() {
        if result.len() >= 1024 || c == '\n' || c == '\r' {
            return None;
        }
        if c.is_whitespace() {
            it.next();
            continue;
        }
        let op = "|&;<>#".contains(c);
        let mut value = String::new();
        let mut literal = true;
        if c == '#' {
            let raw = &line[start..];
            result.push(Word {
                start,
                raw,
                value: raw.into(),
                literal: false,
                operator: true,
            });
            break;
        }
        if op {
            it.next();
            value.push(c);
            if let Some(&(_, next)) = it.peek()
                && ((c == next && c != ';') || c == '|' && next == '&')
            {
                value.push(next);
                it.next();
            }
            if value == "<<" || (value == "&" && it.peek().is_some_and(|&(_, n)| n == '>')) {
                return None;
            }
        } else {
            let mut quote = None;
            while let Some(&(_, ch)) = it.peek() {
                if quote.is_none() && (ch.is_whitespace() || "|&;<>".contains(ch)) {
                    break;
                }
                it.next();
                if matches!(ch, '\n' | '\r' | '\0') {
                    return None;
                }
                if Some(ch) == quote {
                    quote = None;
                    continue;
                }
                if quote.is_none() && matches!(ch, '\'' | '"') {
                    quote = Some(ch);
                    continue;
                }
                if ch == '\\' && (quote != Some('\'') || dialect == Dialect::Fish) {
                    let &(_, next) = it.peek()?;
                    let escape = match quote {
                        Some('\'') => matches!(next, '\\' | '\''),
                        Some('"') => matches!(next, '\\' | '"' | '$' | '\x60'),
                        _ => true,
                    };
                    if escape {
                        if dialect == Dialect::Fish && quote.is_none() && next.is_alphanumeric() {
                            literal = false;
                        }
                        value.push(next);
                        it.next();
                        continue;
                    }
                }
                if quote != Some('\'') {
                    if ch == '\x60'
                        || ch == '$'
                            && it
                                .peek()
                                .is_some_and(|&(_, n)| matches!(n, '(' | '{' | '\'' | '"'))
                        || quote.is_none() && matches!(ch, '(' | ')')
                    {
                        return None;
                    }
                    if matches!(ch, '$' | '!') || quote.is_none() && "*?[{}~".contains(ch) {
                        literal = false;
                    }
                }
                value.push(ch);
            }
            if quote.is_some() {
                return None;
            }
        }
        let end = it.peek().map_or(line.len(), |&(idx, _)| idx);
        result.push(Word {
            start,
            raw: &line[start..end],
            value,
            literal,
            operator: op,
        });
    }
    Some(result)
}

pub fn decode(raw: &str, dialect: Dialect) -> Option<(String, bool)> {
    if raw.is_empty() {
        return Some((String::new(), true));
    }
    let mut w = words(raw, dialect)?;
    let word = w.pop()?;
    (w.is_empty() && !word.operator && word.raw == raw).then_some((word.value, word.literal))
}

/// Find the command after simple assignment or wrapper prefixes. Unknown
/// wrappers and options are left alone rather than guessing their arity.
pub fn command_start(words: &[Word<'_>]) -> Option<usize> {
    let mut i = 0;
    while let Some(w) = words.get(i) {
        if w.raw.split_once('=').is_some_and(|(key, _)| {
            !key.is_empty()
                && key.bytes().enumerate().all(|(n, b)| {
                    b == b'_' || b.is_ascii_alphabetic() || n > 0 && b.is_ascii_digit()
                })
        }) {
            i += 1;
            continue;
        }
        match w.raw {
            "env"
                if words
                    .get(i + 1)
                    .is_none_or(|w| w.raw.starts_with("--") && w.raw != "--") =>
            {
                return Some(i);
            }
            "command" | "env" | "sudo" => {
                i += 1;
                while let Some(next) = words.get(i) {
                    match (w.raw, next.raw) {
                        (_, "--") => {
                            i += 1;
                            break;
                        }
                        ("sudo", "-u" | "-g" | "-H" | "-n" | "-E") => {
                            i += if matches!(next.raw, "-u" | "-g") {
                                2
                            } else {
                                1
                            };
                        }
                        ("env", "-i") => i += 1,
                        _ => break,
                    }
                }
            }
            _ => return Some(i),
        }
    }
    None
}

pub fn fish_quote(value: &str) -> String {
    if super::posix::quote(value) == value {
        return value.into();
    }
    format!("'{}'", value.replace('\\', "\\\\").replace('\'', "\\'"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shell_literals_round_trip_and_subcommands_are_not_evaluated() {
        for d in [Dialect::Bash, Dialect::Zsh, Dialect::Fish] {
            for value in ["d'a t", "🍇\\路径\\", "a\\\\b", "$(whoami)", "a;b|c!", ""] {
                let q = if d == Dialect::Fish {
                    fish_quote(value)
                } else {
                    super::super::posix::quote(value)
                };
                assert_eq!(decode(&q, d), Some((value.into(), true)));
            }
            assert!(words("git switch $(echo x)", d).is_none());
            let w = words("A=1 env B=2 sudo -u guest git switch my\\ branch", d).unwrap();
            assert_eq!(w[command_start(&w).unwrap()].value, "git");
            assert_eq!(w.last().unwrap().value, "my branch");
        }
    }
}
