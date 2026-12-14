use blueberry_core::model::InputContext;

/// Parse without evaluating command substitutions, variable expansions or globs.
/// The shell still owns the original buffer and the final edit.
pub fn context(line: &str, cursor: usize) -> InputContext {
    let Some(left) = line.get(..cursor) else {
        return InputContext {
            suppressed: true,
            ..Default::default()
        };
    };
    let (mut words, mut word) = (Vec::<String>::new(), String::new());
    let mut start = None;
    let mut quote = None;
    let mut escape = false;
    let mut redirect = false;
    let mut comment = false;
    for (i, ch) in left.char_indices() {
        if comment {
            if ch != '\n' {
                continue;
            }
            comment = false
        }
        if escape {
            word.push(ch);
            escape = false;
            continue;
        }
        if ch == '\\' && quote != Some('\'') {
            start.get_or_insert(i);
            escape = true;
            continue;
        }
        if let Some(q) = quote {
            if ch == q { quote = None } else { word.push(ch) }
        } else if ch == '\'' || ch == '"' {
            start.get_or_insert(i);
            quote = Some(ch)
        } else if ch == '#' && start.is_none() {
            comment = true
        } else if ch.is_whitespace() || "|;&><".contains(ch) {
            if start.take().is_some() {
                if !redirect {
                    words.push(std::mem::take(&mut word))
                } else {
                    word.clear();
                    redirect = false
                }
            }
            if "|;&\n".contains(ch) {
                words.clear();
                redirect = false
            }
            if "<>".contains(ch) {
                redirect = true
            }
        } else {
            start.get_or_insert(i);
            word.push(ch)
        }
    }
    let mut end = cursor;
    for ch in line[cursor..].chars() {
        if escape {
            escape = false
        } else if ch == '\\' && quote != Some('\'') {
            escape = true
        } else if let Some(q) = quote {
            if ch == q {
                quote = None
            }
        } else if ch == '\'' || ch == '"' {
            quote = Some(ch)
        } else if ch.is_whitespace() || "|;&><".contains(ch) {
            break;
        }
        end += ch.len_utf8();
    }
    let mut iter = words.into_iter().skip_while(|s| {
        s.split_once('=').is_some_and(|(key, _)| {
            !key.is_empty() && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
    });
    let cmd = iter.next();
    super::nested(InputContext {
        command_position: !redirect && cmd.is_none(),
        command: if redirect {
            "__shell_redirection".into()
        } else {
            cmd.unwrap_or_default()
        },
        arguments: iter.collect(),
        prefix: word,
        replace_start: start.unwrap_or(cursor),
        replace_end: end,
        suppressed: comment,
    })
}

pub fn quote(word: &str) -> String {
    if !word.is_empty()
        && word
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_+.,/:=@%-".contains(&b))
    {
        return word.into();
    }
    format!("'{}'", word.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quoting_and_pipeline() {
        let line = "echo 'a|b' | env X=1 sudo -u me git log --one";
        let c = context(line, line.len());
        assert_eq!(c.command, "git");
        assert_eq!(c.arguments, ["log"]);
        assert_eq!(c.prefix, "--one");
        let line = "cd '中 文' foo";
        let c = context(line, 7);
        assert_eq!(&line[c.replace_start..c.replace_end], "'中 文'");
        assert_eq!(quote("d'a t"), "'d'\\''a t'");
        assert!(context("ls #x", 5).suppressed);
    }
}
