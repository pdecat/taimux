//! Pulling one string field out of a JSON line, without a JSON parser.
//!
//! There is no serde here and there does not need to be. Everything read this
//! way is one line of a transcript or one hook payload, the wanted fields are
//! flat strings, and a dependency that pulls in a derive macro and a parser to
//! find `"cwd"` would be the largest thing in the crate.
//!
//! This module exists because there were **three** copies of it: `hook::json_str`,
//! `indexer::val` (behind `indexer::json_field`) and `version::json_string_field`.
//! Three copies is how `conv` came to depend on `indexer` for a twenty-line
//! string scan, which is a cycle rather than a dependency, and the reason the
//! crate could not be split.
//!
//! **The two behaviours below are deliberately still two.** They differ, and the
//! difference is load-bearing on real data, so folding them into one function
//! would be a silent behaviour change on the transcript path dressed up as a
//! cleanup. Unifying them is a decision with its own test burden, not a
//! side-effect of moving code.

/// The first `"key": "value"` in the text, or None.
///
/// Gives up as soon as the first occurrence of the key is not followed by a
/// string value. That is the right call for the shapes it reads, where the key
/// appears once and a miss means the field is genuinely not there.
pub fn first(text: &str, key: &str) -> Option<String> {
    let needle = format!("\"{}\"", key);
    let start = text.find(&needle)? + needle.len();
    let rest = text[start..].trim_start();
    let rest = rest.strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

/// The first `"key": "value"` in the text, **still looking** past a match that
/// is not one.
///
/// The difference from `first` matters on hook payloads, where the key can
/// legitimately appear earlier inside somebody else's string value: a prompt
/// quoting `"permission_mode"` back at us, or a nested object listing it as a
/// value rather than a key. `first` would read that as "not present" and stop;
/// this keeps going and finds the real field.
///
/// It is not simply better. Scanning on means a key genuinely absent is looked
/// for to the end of the payload, and it can match a later occurrence that
/// `first` would never have reached, so the two are not interchangeable.
pub fn scan(text: &str, key: &str) -> Option<String> {
    let needle = format!("\"{}\"", key);
    let mut from = 0;
    while let Some(at) = text[from..].find(&needle) {
        let after = &text[from + at + needle.len()..];
        let trimmed = after.trim_start();
        if let Some(rest) = trimmed.strip_prefix(':') {
            let rest = rest.trim_start();
            if let Some(rest) = rest.strip_prefix('"') {
                if let Some(end) = rest.find('"') {
                    return Some(rest[..end].to_string());
                }
            }
        }
        from += at + needle.len();
    }
    None
}

/// Whether `"key": [ ... ]` holds anything, looking past decoys the way `scan`
/// does. `None` when the key is not there as an array at all.
///
/// All a hook needs to know about `Stop`'s `background_tasks`: an empty list
/// means the session is done, anything in it means work is still in flight that
/// will wake the session again. What the entries say is not read.
pub fn array_has_items(text: &str, key: &str) -> Option<bool> {
    let needle = format!("\"{}\"", key);
    let mut from = 0;
    while let Some(at) = text[from..].find(&needle) {
        let after = &text[from + at + needle.len()..];
        if let Some(rest) = after.trim_start().strip_prefix(':') {
            if let Some(rest) = rest.trim_start().strip_prefix('[') {
                return Some(!rest.trim_start().starts_with(']'));
            }
        }
        from += at + needle.len();
    }
    None
}

/// `first`, with an absent field as the empty string.
///
/// The transcript readers want a `String` they can compare against a literal,
/// and threading `Option` through them buys nothing: an absent field and an
/// empty one mean the same thing to every one of those call sites.
pub fn field(line: &str, key: &str) -> String {
    first(line, key).unwrap_or_default()
}

/// The first `"key": <integer>` in the text, looking past decoys as `scan` does.
pub fn number(text: &str, key: &str) -> Option<i64> {
    let needle = format!("\"{}\"", key);
    let mut from = 0;
    while let Some(at) = text[from..].find(&needle) {
        let after = &text[from + at + needle.len()..];
        if let Some(rest) = after.trim_start().strip_prefix(':') {
            let rest = rest.trim_start();
            let end = rest
                .char_indices()
                .find(|&(i, c)| !(c.is_ascii_digit() || (i == 0 && c == '-')))
                .map_or(rest.len(), |(i, _)| i);
            if let Ok(n) = rest[..end].parse() {
                return Some(n);
            }
        }
        from += at + needle.len();
    }
    None
}

/// Calls `f(offset, byte, depth, in_string)` for every byte of some JSON, the
/// depth being the nesting BEFORE that byte, so the two readers below agree on
/// what structure is: a brace inside a string is not.
fn walk(text: &str, mut f: impl FnMut(usize, u8, usize, bool)) {
    let (mut depth, mut in_str, mut esc) = (0usize, false, false);
    for (i, b) in text.bytes().enumerate() {
        f(i, b, depth, in_str);
        if in_str {
            match (esc, b) {
                (true, _) => esc = false,
                (false, b'\\') => esc = true,
                (false, b'"') => in_str = false,
                _ => {}
            }
        } else {
            match b {
                b'"' => in_str = true,
                b'{' | b'[' => depth += 1,
                b'}' | b']' => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
    }
}

/// The objects of a JSON array, each as its own text, in order: what
/// `claude agents --json` prints, one pretty-printed object per session.
pub fn objects(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = None;
    walk(text, |i, b, depth, s| match (s, b) {
        (false, b'{') if depth == 1 => start = Some(i),
        (false, b'}') if depth == 2 => {
            if let Some(from) = start.take() {
                out.push(&text[from..=i]);
            }
        }
        _ => {}
    });
    out
}

/// The strings of a JSON array, in order, whatever else is in it left out. The
/// escapes a command line can hold are undone: a quote, a backslash, a slash.
/// Any other is left as it is written, which nothing here compares.
pub fn strings(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut from = None;
    walk(text, |i, b, depth, s| {
        if depth == 1 && b == b'"' && !s {
            from = Some(i + 1);
        } else if let (true, Some(at)) = (s && depth == 1 && b == b'"', from) {
            // an escaped quote is inside the string: an odd run of backslashes
            let slashes = text.as_bytes()[at..i].iter().rev();
            if slashes.take_while(|c| **c == b'\\').count() % 2 == 0 {
                let raw = &text[at..i];
                out.push(
                    raw.replace("\\\\", "\0")
                        .replace("\\\"", "\"")
                        .replace("\\/", "/")
                        .replace('\0', "\\"),
                );
                from = None;
            }
        }
    });
    out
}

/// The object or array a top-level key of `obj` holds, as its own text.
///
/// Read with the same structure `walk` sees, so a key quoted inside some string
/// value, or the same key one level down, is not mistaken for it: a job record
/// keeps the prompt it was started with, and a prompt can say anything.
pub fn member<'a>(obj: &'a str, key: &str) -> Option<&'a str> {
    let want = format!("\"{}\"", key);
    let (mut opened, mut last, mut colon) = (None::<usize>, None::<(usize, usize)>, false);
    let (mut start, mut found) = (None::<usize>, None::<(usize, usize)>);
    let mut was_in = false;
    walk(obj, |i, b, depth, s| {
        if found.is_some() {
            return;
        }
        // a string at depth 1 closed on the byte before this one
        if was_in && !s {
            if let Some(from) = opened.take() {
                last = Some((from, i));
                colon = false;
            }
        }
        was_in = s;
        if s {
            return;
        }
        if let Some(from) = start {
            if depth == 2 && (b == b'}' || b == b']') {
                found = Some((from, i));
            }
            return;
        }
        if depth != 1 {
            return;
        }
        match b {
            b'"' => opened = Some(i),
            b':' => colon = true,
            b'{' | b'[' => {
                if colon && last.is_some_and(|(f, e)| obj[f..e] == want) {
                    start = Some(i);
                }
                last = None;
                colon = false;
            }
            b',' => {
                last = None;
                colon = false;
            }
            _ => {}
        }
    });
    found.map(|(a, b)| &obj[a..=b])
}

/// An object with every nested value replaced by `null`, so a field can only be
/// read at the top level.
///
/// A Claude Code session file keeps `formerNames`, a list of objects that each
/// carry a `sessionId` of their own. Which of those comes first in the text is
/// the writer's business, not a contract, and scanning the whole object could
/// read a conversation the session has already left.
pub fn top_level(obj: &str) -> String {
    let mut out = Vec::with_capacity(obj.len());
    walk(obj, |_, b, depth, s| match (s, b) {
        (false, b'{' | b'[') if depth == 1 => out.extend_from_slice(b"null"),
        // a nested value's own bytes, its closing bracket included, sit deeper
        _ if depth <= 1 => out.push(b),
        _ => {}
    });
    String::from_utf8(out).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_strings_of_an_array_come_out_unescaped() {
        assert_eq!(
            strings(r#"["--name", "a \"b\", c", "d\\", 3, {"x":"no"}, "--model","opus"]"#),
            ["--name", "a \"b\", c", "d\\", "--model", "opus"]
        );
        assert!(strings("[]").is_empty());
    }

    #[test]
    fn an_integer_field() {
        assert_eq!(number(r#"{"pid":67279,"n":-3}"#, "pid"), Some(67279));
        assert_eq!(number("{\n  \"n\" : -3\n}", "n"), Some(-3));
        assert_eq!(number(r#"{"pid":"67279"}"#, "pid"), None);
        // a quoted mention first, then the real field
        assert_eq!(number(r#"{"k":["pid"],"pid":12}"#, "pid"), Some(12));
    }

    /// The member itself, not a mention of its name in some string, and not a
    /// key of the same name one level down.
    #[test]
    fn a_member_is_read_at_the_top_level_only() {
        let t = r#"{"intent":"say \"inFlight\":{\"tasks\":9}","x":{"inFlight":{"tasks":7}},
                    "inFlight":{"tasks":1,"queued":0,"kinds":["local_bash"]},"n":2}"#;
        assert_eq!(
            member(t, "inFlight"),
            Some(r#"{"tasks":1,"queued":0,"kinds":["local_bash"]}"#)
        );
        assert_eq!(member(t, "x"), Some(r#"{"inFlight":{"tasks":7}}"#));
        assert_eq!(
            member(r#"{"k":[1,{"a":[2]}],"z":0}"#, "k"),
            Some(r#"[1,{"a":[2]}]"#)
        );
        // a scalar, a null and an absent key are not members to read
        assert_eq!(member(r#"{"inFlight":null}"#, "inFlight"), None);
        assert_eq!(member(r#"{"n":2}"#, "inFlight"), None);
        assert_eq!(member(r#"{"n":2}"#, "n"), None);
    }

    #[test]
    fn an_array_splits_into_its_objects_whatever_their_strings_hold() {
        let t = "[\n  {\n    \"id\": \"a\",\n    \"name\": \"has } and { in it\"\n  },\n  {\"id\":\"b\",\"meta\":{\"x\":[1,{\"y\":2}]}}\n]";
        let o = objects(t);
        assert_eq!(o.len(), 2);
        assert_eq!(scan(o[0], "name").as_deref(), Some("has } and { in it"));
        assert!(o[1].ends_with("}}"), "{}", o[1]);
        assert_eq!(objects("[]"), Vec::<&str>::new());
        assert_eq!(objects("not json"), Vec::<&str>::new());
    }

    /// The case `top_level` exists for: a session file names the conversations
    /// it left in a nested list, and those must never be read as its own.
    #[test]
    fn a_nested_value_cannot_answer_for_a_top_level_field() {
        let t = r#"{"formerNames":[{"name":"x","sessionId":"OLD"}],"pid":1,"sessionId":"NEW","tags":{"a":"}"}}"#;
        let flat = top_level(t);
        assert_eq!(
            flat,
            r#"{"formerNames":null,"pid":1,"sessionId":"NEW","tags":null}"#
        );
        assert_eq!(scan(&flat, "sessionId").as_deref(), Some("NEW"));
        assert_eq!(
            scan(t, "sessionId").as_deref(),
            Some("OLD"),
            "why this exists"
        );
    }

    #[test]
    fn a_plain_field() {
        assert_eq!(first(r#"{"a":"b"}"#, "a").as_deref(), Some("b"));
        assert_eq!(scan(r#"{"a":"b"}"#, "a").as_deref(), Some("b"));
        assert_eq!(field(r#"{"a":"b"}"#, "a"), "b");
    }

    #[test]
    fn whitespace_around_the_colon_is_allowed() {
        let t = "{\n  \"version\"  :   \"1.2.3\"\n}";
        assert_eq!(first(t, "version").as_deref(), Some("1.2.3"));
        assert_eq!(scan(t, "version").as_deref(), Some("1.2.3"));
    }

    #[test]
    fn an_absent_field() {
        assert_eq!(first("{}", "version"), None);
        assert_eq!(scan("{}", "version"), None);
        assert_eq!(field("{}", "version"), "");
    }

    /// The one case that separates them, and the reason both survive the merge.
    ///
    /// A decoy only counts if it is the key **exactly as quoted**, `"key"`, since
    /// that is the needle. Prose mentioning the bare word does not divert either
    /// function, and neither does an escaped `\"key\"`, because the backslash
    /// sits where the closing quote would have to be and the needle simply does
    /// not match there. Both are asserted, because both look like they should
    /// diverge and neither does.
    #[test]
    fn only_scan_looks_past_a_false_first_hit() {
        let prose = r#"{"prompt":"what is permission_mode for","permission_mode":"plan"}"#;
        assert_eq!(scan(prose, "permission_mode").as_deref(), Some("plan"));
        assert_eq!(first(prose, "permission_mode").as_deref(), Some("plan"));

        let escaped = r#"{"note":"\"permission_mode\" is unset","permission_mode":"plan"}"#;
        assert_eq!(scan(escaped, "permission_mode").as_deref(), Some("plan"));
        assert_eq!(first(escaped, "permission_mode").as_deref(), Some("plan"));

        // A quoted token that is NOT a key: the needle matches, and what follows
        // is `]` rather than a colon. THIS is where they part company.
        let listed = r#"{"fields":["permission_mode"],"permission_mode":"plan"}"#;
        assert_eq!(scan(listed, "permission_mode").as_deref(), Some("plan"));
        assert_eq!(first(listed, "permission_mode"), None);
    }

    #[test]
    fn an_array_is_empty_or_not() {
        let done = r#"{"hook_event_name":"Stop","background_tasks":[],"session_crons":[]}"#;
        assert_eq!(array_has_items(done, "background_tasks"), Some(false));
        let busy = r#"{"background_tasks":[ {"id":"t1","type":"shell","status":"running"} ]}"#;
        assert_eq!(array_has_items(busy, "background_tasks"), Some(true));
        assert_eq!(array_has_items(r#"{"a":1}"#, "background_tasks"), None);
        // the key quoted as somebody's value, then the real one
        let decoy = r#"{"fields":["background_tasks"],"background_tasks":[ ]}"#;
        assert_eq!(array_has_items(decoy, "background_tasks"), Some(false));
    }

    #[test]
    fn a_non_string_value_is_not_a_match() {
        assert_eq!(first(r#"{"n":12}"#, "n"), None);
        assert_eq!(field(r#"{"n":12}"#, "n"), "");
    }
}
