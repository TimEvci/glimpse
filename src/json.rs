#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

const MAX_DEPTH: usize = 128;

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
    depth: usize,
}

impl Parser<'_> {
    fn err(&self, msg: &str) -> String {
        let before = &self.s[..self.i.min(self.s.len())];
        let line = before.iter().filter(|&&b| b == b'\n').count() + 1;
        let col = before.iter().rev().take_while(|&&b| b != b'\n').count() + 1;
        format!("line {line}, column {col}: {msg}")
    }
    fn ws(&mut self) {
        while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }
    fn eat(&mut self, c: u8) -> Result<(), String> {
        self.ws();
        if self.s.get(self.i) == Some(&c) {
            self.i += 1;
            Ok(())
        } else {
            Err(self.err(&format!("expected '{}'", c as char)))
        }
    }
    fn with_depth<T>(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<T, String>,
    ) -> Result<T, String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            self.depth -= 1;
            return Err(self.err("nesting limit exceeded"));
        }
        let res = f(self);
        self.depth -= 1;
        res
    }
    fn value(&mut self) -> Result<Json, String> {
        self.ws();
        match self.s.get(self.i) {
            Some(b'{') => self.with_depth(|p| {
                p.i += 1;
                let mut fields = Vec::new();
                p.ws();
                if p.s.get(p.i) == Some(&b'}') {
                    p.i += 1;
                    return Ok(Json::Obj(fields));
                }
                loop {
                    p.ws();
                    let Json::Str(k) = p.string()? else {
                        unreachable!()
                    };
                    p.eat(b':')?;
                    let v = p.value()?;
                    if fields.iter().any(|(f, _)| *f == k) {
                        return Err(p.err(&format!("duplicate key \"{k}\"")));
                    }
                    fields.push((k, v));
                    p.ws();
                    match p.s.get(p.i) {
                        Some(b',') => p.i += 1,
                        Some(b'}') => {
                            p.i += 1;
                            return Ok(Json::Obj(fields));
                        }
                        _ => return Err(p.err("expected ',' or '}'")),
                    }
                }
            }),
            Some(b'[') => self.with_depth(|p| {
                p.i += 1;
                let mut items = Vec::new();
                p.ws();
                if p.s.get(p.i) == Some(&b']') {
                    p.i += 1;
                    return Ok(Json::Arr(items));
                }
                loop {
                    items.push(p.value()?);
                    p.ws();
                    match p.s.get(p.i) {
                        Some(b',') => p.i += 1,
                        Some(b']') => {
                            p.i += 1;
                            return Ok(Json::Arr(items));
                        }
                        _ => return Err(p.err("expected ',' or ']'")),
                    }
                }
            }),
            Some(b'"') => self.string(),
            Some(b't') if self.s[self.i..].starts_with(b"true") => {
                self.i += 4;
                Ok(Json::Bool(true))
            }
            Some(b'f') if self.s[self.i..].starts_with(b"false") => {
                self.i += 5;
                Ok(Json::Bool(false))
            }
            Some(b'n') if self.s[self.i..].starts_with(b"null") => {
                self.i += 4;
                Ok(Json::Null)
            }
            Some(c) if *c == b'-' || c.is_ascii_digit() => {
                let start = self.i;
                while self.i < self.s.len()
                    && matches!(
                        self.s[self.i],
                        b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9'
                    )
                {
                    self.i += 1;
                }
                let t = std::str::from_utf8(&self.s[start..self.i]).unwrap();
                t.parse()
                    .map(Json::Num)
                    .map_err(|_| self.err(&format!("bad number {t}")))
            }
            _ => Err(self.err("expected a value")),
        }
    }
    fn string(&mut self) -> Result<Json, String> {
        if self.s.get(self.i) != Some(&b'"') {
            return Err(self.err("expected a string"));
        }
        self.i += 1;
        let mut out = String::new();
        loop {
            let Some(&c) = self.s.get(self.i) else {
                return Err(self.err("unterminated string"));
            };
            self.i += 1;
            match c {
                b'"' => return Ok(Json::Str(out)),
                b'\\' => {
                    let e = *self.s.get(self.i).ok_or_else(|| self.err("bad escape"))?;
                    self.i += 1;
                    match e {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'n' => out.push('\n'),
                        b't' => out.push('\t'),
                        b'r' => out.push('\r'),
                        b'u' => {
                            let end = self.i.checked_add(4).ok_or_else(|| self.err("bad \\u"))?;
                            let slice =
                                self.s.get(self.i..end).ok_or_else(|| self.err("bad \\u"))?;
                            let hex =
                                std::str::from_utf8(slice).map_err(|_| self.err("bad \\u"))?;
                            let cp =
                                u32::from_str_radix(hex, 16).map_err(|_| self.err("bad \\u"))?;
                            out.push(char::from_u32(cp).unwrap_or('\u{fffd}'));
                            self.i = end;
                        }
                        _ => return Err(self.err("bad escape")),
                    }
                }
                _ => {
                    let start = self.i - 1;
                    let mut end = self.i;
                    while end < self.s.len() && self.s[end] != b'"' && self.s[end] != b'\\' {
                        end += 1;
                    }
                    out.push_str(
                        std::str::from_utf8(&self.s[start..end])
                            .map_err(|_| self.err("invalid UTF-8"))?,
                    );
                    self.i = end;
                }
            }
        }
    }
}

impl Json {
    pub fn parse(text: &str) -> Result<Json, String> {
        let mut p = Parser {
            s: text.as_bytes(),
            i: 0,
            depth: 0,
        };
        let v = p.value()?;
        p.ws();
        if p.i != p.s.len() {
            return Err(p.err("trailing characters"));
        }
        Ok(v)
    }

    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(f) => f.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn num(&self) -> Option<f64> {
        match self {
            Json::Num(n) => Some(*n),
            _ => None,
        }
    }

    pub fn arr(&self) -> Option<&[Json]> {
        match self {
            Json::Arr(a) => Some(a),
            _ => None,
        }
    }

    pub fn keys(&self) -> Vec<&str> {
        match self {
            Json::Obj(f) => f.iter().map(|(k, _)| k.as_str()).collect(),
            _ => Vec::new(),
        }
    }

    pub fn canonical(&self) -> String {
        match self {
            Json::Null => "null".into(),
            Json::Bool(b) => b.to_string(),
            Json::Num(n) if n.fract() == 0.0 && n.abs() < 1e15 => format!("{}", *n as i64),
            Json::Num(n) => format!("{n}"),
            Json::Str(s) => quote(s),
            Json::Arr(a) => format!(
                "[{}]",
                a.iter().map(Json::canonical).collect::<Vec<_>>().join(",")
            ),
            Json::Obj(f) => {
                let mut f: Vec<_> = f.iter().collect();
                f.sort_by(|a, b| a.0.cmp(&b.0));
                format!(
                    "{{{}}}",
                    f.iter()
                        .map(|(k, v)| format!("{}:{}", quote(k), v.canonical()))
                        .collect::<Vec<_>>()
                        .join(",")
                )
            }
        }
    }
}

pub fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncated_unicode_escapes_return_err() {
        for input in [
            r#""\u""#,
            r#""\u0""#,
            r#""\u00""#,
            r#""\u004""#,
            "\"\\u004",
            "\"\\u000\u{00e9}\"",
            r#""\uZZZZ""#,
        ] {
            let err = Json::parse(input).expect_err(&format!("expected error for {input:?}"));
            assert!(
                err.contains("bad \\u"),
                "unexpected error for {input:?}: {err}"
            );
        }
        assert_eq!(Json::parse(r#""\u0041""#), Ok(Json::Str("A".into())));
    }

    #[test]
    fn nesting_depth_limit_arrays() {
        let at_limit = "[".repeat(MAX_DEPTH) + &"]".repeat(MAX_DEPTH);
        assert!(Json::parse(&at_limit).is_ok());

        let over_limit = "[".repeat(MAX_DEPTH + 1) + &"]".repeat(MAX_DEPTH + 1);
        let err = Json::parse(&over_limit).expect_err("expected nesting limit error");
        assert!(
            err.contains("nesting limit exceeded"),
            "unexpected error: {err}"
        );

        let deep = "[".repeat(50_000) + &"]".repeat(50_000);
        let err = Json::parse(&deep).expect_err("expected nesting limit error");
        assert!(
            err.contains("nesting limit exceeded"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn nesting_depth_limit_objects_and_mixed() {
        let at_limit = r#"{"a":"#.repeat(MAX_DEPTH - 1) + "{}" + &"}".repeat(MAX_DEPTH - 1);
        assert!(Json::parse(&at_limit).is_ok());

        let over_limit = r#"{"a":"#.repeat(MAX_DEPTH) + "{}" + &"}".repeat(MAX_DEPTH);
        let err = Json::parse(&over_limit).expect_err("expected nesting limit error");
        assert!(
            err.contains("nesting limit exceeded"),
            "unexpected error: {err}"
        );

        let mixed_over = r#"[{"a":"#.repeat(MAX_DEPTH) + "null" + &"}]".repeat(MAX_DEPTH);
        let err = Json::parse(&mixed_over).expect_err("expected nesting limit error");
        assert!(
            err.contains("nesting limit exceeded"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn sibling_containers_do_not_accumulate_depth() {
        let count = MAX_DEPTH * 2;
        let empty_siblings = format!(
            "[{}]",
            (0..count)
                .map(|i| if i % 2 == 0 { "[]" } else { "{}" })
                .collect::<Vec<_>>()
                .join(",")
        );
        assert!(Json::parse(&empty_siblings).is_ok());

        let nonempty_siblings = format!(
            "[{}]",
            (0..count)
                .map(|i| if i % 2 == 0 { "[1]" } else { r#"{"k":1}"# })
                .collect::<Vec<_>>()
                .join(",")
        );
        assert!(Json::parse(&nonempty_siblings).is_ok());
    }

    #[test]
    fn valid_case_files_parse() {
        for text in [
            include_str!("../cases/pay-double-click.json"),
            include_str!("../cases/pay-double-click-fixed.json"),
        ] {
            let parsed = Json::parse(text).expect("valid case file should parse");
            assert!(parsed.get("case").and_then(Json::str).is_some());
        }
    }
}
