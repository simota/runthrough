//! Runner protocol: environment files (`GITHUB_OUTPUT`, `GITHUB_ENV`, ...) and
//! stdout workflow commands (`::set-output`, `::add-mask::`, `::group::`, ...).

use anyhow::{bail, Result};
use indexmap::IndexMap;

/// Parse a `GITHUB_OUTPUT` / `GITHUB_ENV` / `GITHUB_STATE` file:
/// `name=value` lines and `name<<DELIM` heredocs.
pub fn parse_env_file(text: &str) -> Result<IndexMap<String, String>> {
    let mut out = IndexMap::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        if line.trim().is_empty() {
            continue;
        }
        let heredoc = line.find("<<");
        let eq = line.find('=');
        match (heredoc, eq) {
            (Some(h), e) if e.is_none_or(|e| h < e) => {
                let name = line[..h].to_string();
                let delim = &line[h + 2..];
                let mut body: Vec<&str> = Vec::new();
                loop {
                    match lines.next() {
                        Some(l) if l == delim => break,
                        Some(l) => body.push(l),
                        None => bail!("matching delimiter '{delim}' not found for '{name}'"),
                    }
                }
                out.insert(name, body.join("\n"));
            }
            (_, Some(e)) => {
                out.insert(line[..e].to_string(), line[e + 1..].to_string());
            }
            _ => bail!("invalid line in environment file: {line}"),
        }
    }
    Ok(out)
}

#[derive(Debug, PartialEq)]
pub enum Command {
    SetOutput(String, String),
    SaveState(String, String),
    AddMask(String),
    AddPath(String),
    SetEnv(String, String),
    Group(String),
    EndGroup,
    Annotation {
        level: String,
        message: String,
    },
    Debug(String),
    StopCommands(String),
    /// `::add-matcher::path`: a problem matcher file.
    AddMatcher(String),
    /// `::remove-matcher owner=x::`.
    RemoveMatcher(String),
}

/// Recognise a `::command key=val,...::message` line.
pub fn parse_command(line: &str) -> Option<Command> {
    let line = line.trim_start();
    // `::name k=v,k=v::message`, or Azure DevOps style `##[name k=v;k=v]message`.
    let (head, msg, sep) = if let Some(rest) = line.strip_prefix("::") {
        let end = rest.find("::")?;
        (&rest[..end], unescape_data(&rest[end + 2..]), ',')
    } else {
        let rest = line.strip_prefix("##[")?;
        let end = rest.find(']')?;
        (&rest[..end], unescape_data(&rest[end + 1..]), ';')
    };
    let (name, props) = match head.split_once(' ') {
        Some((n, p)) => (n, p),
        None => (head, ""),
    };
    let prop = |key: &str| -> String {
        props
            .split(sep)
            .filter_map(|kv| kv.split_once('='))
            .find(|(k, _)| k.trim() == key)
            .map(|(_, v)| unescape_prop(v))
            .unwrap_or_default()
    };
    Some(match name {
        "set-output" => Command::SetOutput(prop("name"), msg),
        "save-state" => Command::SaveState(prop("name"), msg),
        "set-env" => Command::SetEnv(prop("name"), msg),
        "add-path" => Command::AddPath(msg),
        "add-mask" => Command::AddMask(msg),
        "group" => Command::Group(msg),
        "endgroup" => Command::EndGroup,
        "debug" => Command::Debug(msg),
        "error" | "warning" | "notice" => Command::Annotation {
            level: name.to_string(),
            message: msg,
        },
        "stop-commands" => Command::StopCommands(msg),
        "add-matcher" => Command::AddMatcher(msg),
        "remove-matcher" => Command::RemoveMatcher(prop("owner")),
        _ => return None,
    })
}

fn unescape_data(s: &str) -> String {
    s.replace("%0D", "\r")
        .replace("%0A", "\n")
        .replace("%25", "%")
}

/// Like GitHub, `%25` is decoded last: `%253A` is a literal `%3A`.
fn unescape_prop(s: &str) -> String {
    s.replace("%0D", "\r")
        .replace("%0A", "\n")
        .replace("%3A", ":")
        .replace("%2C", ",")
        .replace("%25", "%")
}

/// Replace every value in `masks` with `***`, looking for each value in turn:
/// the reference for `Masks::mask`, and its fallback when the values are too
/// many for one searcher. Like GitHub's runner, the values are all found in the
/// line first and overlapping ones merged, so a shorter mask registered earlier
/// cannot leave the rest of a longer one shown.
fn mask(line: &str, masks: &[String]) -> String {
    let mut hits: Vec<(usize, usize)> = Vec::new();
    for m in masks.iter().filter(|m| !m.is_empty()) {
        let mut from = 0;
        while let Some(i) = line[from..].find(m.as_str()) {
            let start = from + i;
            hits.push((start, start + m.len()));
            // Overlapping occurrences too: `aaa` holds `aa` twice.
            from = start + line[start..].chars().next().map_or(1, char::len_utf8);
        }
    }
    redact(line, hits)
}

/// `line` with the byte ranges `hits` (merged where they overlap or touch)
/// replaced by `***`.
fn redact(line: &str, mut hits: Vec<(usize, usize)>) -> String {
    // Most lines hold no secret.
    if hits.is_empty() {
        return line.to_string();
    }
    hits.sort_unstable();
    let mut out = String::with_capacity(line.len());
    let mut copied = 0;
    let mut hits = hits.into_iter().peekable();
    while let Some((start, mut end)) = hits.next() {
        while let Some(&(s, e)) = hits.peek() {
            if s > end {
                break;
            }
            end = end.max(e);
            hits.next();
        }
        out.push_str(&line[copied..start]);
        out.push_str("***");
        copied = end;
    }
    out.push_str(&line[copied..]);
    out
}

/// The values a run masks, with one searcher for all of them, built when a
/// line is first masked after a change (looking for each value in turn cost
/// every line of output once per value).
#[derive(Default)]
pub struct Masks {
    values: Vec<String>,
    searcher: std::sync::OnceLock<Option<aho_corasick::AhoCorasick>>,
}

impl Masks {
    #[cfg(test)]
    pub fn values(&self) -> &[String] {
        &self.values
    }

    /// Mask the secret `value` and each of its lines. Output is masked one line
    /// at a time, so a multi-line secret can only be matched line by line, as
    /// GitHub's runner does; blank and whitespace-only lines are not masked.
    pub fn add_secret(&mut self, value: &str) {
        for m in std::iter::once(value).chain(value.lines()) {
            if !m.trim().is_empty() {
                self.add(m);
            }
        }
    }

    /// Add `value` unless it is empty or already there; a value registered
    /// again (actions often set the same secret on every call) does not add to
    /// the work of every line.
    fn add(&mut self, value: &str) {
        if !value.is_empty() && !self.values.iter().any(|v| v == value) {
            self.values.push(value.to_string());
            self.searcher = std::sync::OnceLock::new();
        }
    }

    /// `mask(line, self.values())`, borrowing `line` when nothing is masked.
    pub fn mask<'a>(&self, line: &'a str) -> std::borrow::Cow<'a, str> {
        if self.values.is_empty() {
            return line.into();
        }
        let searcher = self.searcher.get_or_init(|| {
            // Standard semantics report every occurrence of every value,
            // overlapping ones included, as `mask` finds them.
            aho_corasick::AhoCorasick::new(&self.values).ok()
        });
        match searcher {
            Some(ac) => {
                if !ac.is_match(line) {
                    return line.into();
                }
                let hits = ac
                    .find_overlapping_iter(line)
                    .map(|m| (m.start(), m.end()))
                    .collect();
                redact(line, hits).into()
            }
            // Too large for the searcher: look for each value.
            None => mask(line, &self.values).into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_file() {
        let f = parse_env_file("a=1\nmulti<<EOF\nline1\nline2\nEOF\nb=x=y\n").unwrap();
        assert_eq!(f["a"], "1");
        assert_eq!(f["multi"], "line1\nline2");
        assert_eq!(f["b"], "x=y");
        assert!(parse_env_file("x<<EOF\nno end").is_err());
    }

    #[test]
    fn workflow_commands() {
        assert_eq!(
            parse_command("::set-output name=v::1.0"),
            Some(Command::SetOutput("v".into(), "1.0".into()))
        );
        assert_eq!(
            parse_command("::add-mask::s3cr3t"),
            Some(Command::AddMask("s3cr3t".into()))
        );
        assert_eq!(parse_command("::endgroup::"), Some(Command::EndGroup));
        assert_eq!(
            parse_command("::error file=a.rs,line=1::bad%0Athing"),
            Some(Command::Annotation {
                level: "error".into(),
                message: "bad\nthing".into()
            })
        );
        assert_eq!(
            parse_command("::set-output name=a%253Ab::v"),
            Some(Command::SetOutput("a%3Ab".into(), "v".into()))
        );
        assert_eq!(parse_command("plain output"), None);
        assert_eq!(
            parse_command("::add-matcher::/x/tsc.json"),
            Some(Command::AddMatcher("/x/tsc.json".into()))
        );
        assert_eq!(
            parse_command("::remove-matcher owner=tsc::"),
            Some(Command::RemoveMatcher("tsc".into()))
        );
        assert_eq!(
            parse_command("##[set-output name=az;]azure"),
            Some(Command::SetOutput("az".into(), "azure".into()))
        );
        assert_eq!(
            parse_command("##[warning file=a.rs;line=2]careful"),
            Some(Command::Annotation {
                level: "warning".into(),
                message: "careful".into()
            })
        );
    }

    #[test]
    fn masking() {
        assert_eq!(mask("token=abc123 ok", &["abc123".into()]), "token=*** ok");
        // Overlapping values are hidden as one, whatever their order.
        assert_eq!(mask("abcd bcd", &["abc".into(), "bcd".into()]), "*** ***");
        assert_eq!(
            mask(
                "long=mypassword123",
                &["pass".into(), "mypassword123".into()]
            ),
            "long=***"
        );
        assert_eq!(mask("aaaa é aa", &["aa".into()]), "*** é ***");
        assert_eq!(mask("no secret here", &["abc".into()]), "no secret here");
    }

    #[test]
    fn masks_find_what_mask_finds() {
        let cases: &[(&str, &[&str])] = &[
            ("token=abc123 ok", &["abc123"]),
            ("abcd bcd", &["abc", "bcd"]),
            ("abcd bcd", &["bcd", "abc"]),
            ("long=mypassword123", &["pass", "mypassword123"]),
            ("aaaa é aa", &["aa"]),
            ("ééé aéé", &["éé", "aé"]),
            ("no secret here", &["abc"]),
            ("abcdef", &["abc", "bcdef"]),
            ("abcdef", &["abc", "def"]),
            ("x", &[]),
            ("ab ab", &["ab", "ab "]),
        ];
        for (line, values) in cases {
            let values: Vec<String> = values.iter().map(|v| v.to_string()).collect();
            let mut masks = Masks::default();
            for v in &values {
                masks.add(v);
            }
            assert_eq!(masks.mask(line), mask(line, &values), "{line:?} {values:?}");
        }
        // A value added later is masked from then on.
        let mut masks = Masks::default();
        masks.add("one");
        assert_eq!(masks.mask("one two"), "*** two");
        masks.add("two");
        masks.add("two");
        assert_eq!(masks.values(), ["one", "two"]);
        assert_eq!(masks.mask("one two"), "*** ***");
    }

    #[test]
    fn multi_line_secrets_are_masked_line_by_line() {
        let mut masks = Masks::default();
        masks.add_secret("-----BEGIN-----\r\nAAA\n\n  \nBBB");
        masks.add_secret("AAA");
        masks.add_secret("  ");
        masks.add_secret("");
        assert_eq!(
            masks.values(),
            [
                "-----BEGIN-----\r\nAAA\n\n  \nBBB",
                "-----BEGIN-----",
                "AAA",
                "BBB"
            ]
        );
        assert_eq!(masks.mask("key BBB end"), "key *** end");
    }
}
