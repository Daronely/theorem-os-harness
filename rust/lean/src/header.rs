//! Lean file directives and import spans, with UTF-16 offsets for source rewrites.
use regex::Regex;
use serde::Serialize;
use std::sync::LazyLock;

static NAME: LazyLock<Regex> = LazyLock::new(|| {
    let part = r"(?:[\p{L}_][\p{L}\p{M}\p{N}_']*|«[^»\n]+»)";
    Regex::new(&format!(r"^{part}(?:\.{part})*")).unwrap()
});
fn boundary(token: &str) -> bool {
    matches!(
        token,
        "import"
            | "public"
            | "private"
            | "meta"
            | "namespace"
            | "section"
            | "end"
            | "theorem"
            | "lemma"
            | "def"
            | "example"
            | "abbrev"
            | "opaque"
            | "instance"
            | "inductive"
            | "structure"
            | "class"
            | "axiom"
            | "constant"
            | "variable"
            | "universe"
            | "open"
            | "export"
            | "set_option"
            | "attribute"
            | "noncomputable"
            | "unsafe"
            | "syntax"
            | "macro"
            | "elab"
            | "notation"
            | "infix"
            | "infixl"
            | "infixr"
            | "prefix"
            | "postfix"
            | "initialize"
            | "builtin_initialize"
    )
}

struct Lexer<'a> {
    source: &'a str,
    offset: usize,
    start: usize,
}
impl<'a> Lexer<'a> {
    fn advance(&mut self, bytes: usize) {
        self.offset += self.source[..bytes].encode_utf16().count();
        self.source = &self.source[bytes..];
    }
    fn next(&mut self, same_line: bool) -> Result<Option<&'a str>, String> {
        loop {
            let skipped = self.source.trim_start_matches(|c| {
                super::space(c) && !(same_line && matches!(c, '\n' | '\r'))
            });
            self.advance(self.source.len() - skipped.len());
            if self.source.starts_with("--") {
                self.advance(self.source.find('\n').unwrap_or(self.source.len()));
            } else if self.source.starts_with("/-") {
                let bytes = self.source.as_bytes();
                let (mut end, mut depth) = (2, 1);
                while depth != 0 {
                    match bytes.get(end..end + 2) {
                        Some(b"/-") => {
                            depth += 1;
                            end += 2;
                        }
                        Some(b"-/") => {
                            depth -= 1;
                            end += 2;
                        }
                        Some(_) => end += 1,
                        None => return Err("math_construction_unclosed_header_comment".into()),
                    }
                }
                self.advance(end);
            } else {
                break;
            }
        }
        self.start = self.offset;
        let token = NAME.find(self.source).map(|m| m.as_str());
        if let Some(t) = token {
            self.advance(t.len());
        }
        Ok(token)
    }
}
#[derive(Serialize)]
pub struct Import {
    pub name: String,
    pub start: usize,
    pub end: usize,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Header {
    /// UTF-16 offset after the optional module and prelude directives.
    pub directives_end: usize,
    pub imports: Vec<Import>,
}
pub fn header(source: &str) -> Result<Header, String> {
    let mut lexer = Lexer {
        source,
        offset: 0,
        start: 0,
    };
    let mut token = lexer.next(false)?;
    let mut header = Header {
        directives_end: 0,
        imports: Vec::new(),
    };
    while matches!(token, Some("prelude" | "module")) {
        token = lexer.next(true)?;
        header.directives_end = lexer.start;
        if token.is_none() {
            token = lexer.next(false)?;
        }
    }
    while matches!(token, Some("import" | "public" | "private" | "meta")) {
        while matches!(token, Some("public" | "private" | "meta")) {
            token = lexer.next(false)?;
        }
        if token != Some("import") {
            break;
        }
        token = lexer.next(false)?;
        if token == Some("all") {
            token = lexer.next(false)?;
        }
        if token.is_none_or(boundary) {
            return Err("math_construction_invalid_import".into());
        }
        while let Some(name) = token.filter(|t| !boundary(t)) {
            header.imports.push(Import {
                name: name.into(),
                start: lexer.start,
                end: lexer.offset,
            });
            token = lexer.next(false)?;
        }
    }
    Ok(header)
}
