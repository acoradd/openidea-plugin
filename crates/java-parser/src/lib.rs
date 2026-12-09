//! A small, error-tolerant Java declaration parser shared by the plugins: package, imports, the
//! top-level types with their annotations, fields, methods and record
//! components. Method bodies and initializers are skipped. Every offset is a
//! byte offset into the parsed text.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Ident,
    /// A string literal; `closed` is false when the line ended first.
    Str {
        closed: bool,
    },
    TextBlock,
    Char,
    Num,
    Punct(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    pub kind: Kind,
    pub start: usize,
    pub end: usize,
}

fn ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_' || c == '$'
}

fn ident_part(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

pub fn tokenize(text: &str) -> Vec<Token> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
        } else if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            i = bytes[i..]
                .iter()
                .position(|&c| c == b'\n')
                .map_or(bytes.len(), |n| i + n);
        } else if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i = text[i + 2..]
                .find("*/")
                .map_or(bytes.len(), |n| i + 2 + n + 2);
        } else if text[i..].starts_with("\"\"\"") {
            let end = text[i + 3..]
                .find("\"\"\"")
                .map_or(bytes.len(), |n| i + 3 + n + 3);
            out.push(Token {
                kind: Kind::TextBlock,
                start: i,
                end,
            });
            i = end;
        } else if b == b'"' || b == b'\'' {
            let mut j = i + 1;
            let mut closed = false;
            while j < bytes.len() {
                match bytes[j] {
                    b'\n' | b'\r' => break,
                    b'\\' => j += 2,
                    c if c == b => {
                        j += 1;
                        closed = true;
                        break;
                    }
                    _ => j += 1,
                }
            }
            let end = j.min(bytes.len());
            let kind = if b == b'"' {
                Kind::Str { closed }
            } else {
                Kind::Char
            };
            out.push(Token {
                kind,
                start: i,
                end,
            });
            i = end;
        } else if b.is_ascii_digit() {
            let mut j = i;
            while j < bytes.len()
                && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_' || bytes[j] == b'.')
            {
                j += 1;
            }
            out.push(Token {
                kind: Kind::Num,
                start: i,
                end: j,
            });
            i = j;
        } else if b.is_ascii() && !ident_start(b as char) {
            out.push(Token {
                kind: Kind::Punct(b),
                start: i,
                end: i + 1,
            });
            i += 1;
        } else {
            let c = text[i..].chars().next().unwrap_or(' ');
            if ident_start(c) {
                let mut j = i;
                for (k, c) in text[i..].char_indices() {
                    if !ident_part(c) {
                        break;
                    }
                    j = i + k + c.len_utf8();
                }
                out.push(Token {
                    kind: Kind::Ident,
                    start: i,
                    end: j,
                });
                i = j;
            } else {
                i += c.len_utf8();
            }
        }
    }
    out
}

/// A string literal's content (quotes excluded) and its byte range.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StrValue {
    pub text: String,
    pub start: usize,
    pub end: usize,
    pub closed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Str(StrValue),
    Annotation(Annotation),
    Array(Vec<Value>),
    /// String literals joined with `+` (text blocks included), in order.
    Concat(Vec<StrValue>),
    /// Anything else, as written (whitespace removed): `true`, `Foo.class`…
    Other(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Arg {
    /// `None` for the single unnamed `value`.
    pub key: Option<String>,
    pub value: Value,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Annotation {
    /// The simple name (`Mapping` for `@org.mapstruct.Mapping`).
    pub name: String,
    pub start: usize,
    pub end: usize,
    pub args: Vec<Arg>,
    /// Whether its argument list was closed before the declaration went on.
    pub closed: bool,
}

impl Annotation {
    pub fn arg(&self, key: &str) -> Option<&Value> {
        self.args
            .iter()
            .find(|a| a.key.as_deref() == Some(key) || (key == "value" && a.key.is_none()))
            .map(|a| &a.value)
    }

    pub fn is_true(&self, key: &str) -> bool {
        matches!(self.arg(key), Some(Value::Other(v)) if v == "true")
    }
}

pub fn has(annotations: &[Annotation], name: &str) -> bool {
    annotations.iter().any(|a| a.name == name)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Param {
    pub ty: String,
    pub name: String,
    pub name_start: usize,
    pub annotations: Vec<Annotation>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Method {
    pub name: String,
    pub name_start: usize,
    /// `None` for a constructor.
    pub ret: Option<String>,
    pub params: Vec<Param>,
    pub annotations: Vec<Annotation>,
    pub modifiers: Vec<String>,
    pub has_body: bool,
    /// Where its annotations and modifiers begin.
    pub decl_start: usize,
}

impl Method {
    pub fn is(&self, modifier: &str) -> bool {
        self.modifiers.iter().any(|m| m == modifier)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub name_start: usize,
    pub ty: String,
    pub annotations: Vec<Annotation>,
    pub modifiers: Vec<String>,
}

impl Field {
    pub fn is(&self, modifier: &str) -> bool {
        self.modifiers.iter().any(|m| m == modifier)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TypeDecl {
    /// `class`, `interface`, `enum`, `record` or `@interface`.
    pub kind: String,
    pub name: String,
    pub name_start: usize,
    pub annotations: Vec<Annotation>,
    pub modifiers: Vec<String>,
    pub extends: Vec<String>,
    pub components: Vec<Param>,
    pub fields: Vec<Field>,
    pub methods: Vec<Method>,
    /// Member types (`Outer.Inner`).
    pub nested: Vec<TypeDecl>,
}

/// The type named `name` in `types`, top-level first, then nested ones.
pub fn find_type<'a>(types: &'a [TypeDecl], name: &str) -> Option<&'a TypeDecl> {
    types
        .iter()
        .find(|t| t.name == name)
        .or_else(|| types.iter().find_map(|t| find_type(&t.nested, name)))
}

/// Every type in `types`, nested ones included.
pub fn all_types(types: &[TypeDecl]) -> Vec<&TypeDecl> {
    let mut out = Vec::new();
    for t in types {
        out.push(t);
        out.extend(all_types(&t.nested));
    }
    out
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JavaFile {
    pub package: Option<String>,
    /// Single-type and on-demand (`a.b.*`) imports; static ones are left out.
    pub imports: Vec<String>,
    pub types: Vec<TypeDecl>,
}

const MODIFIERS: [&str; 14] = [
    "public",
    "protected",
    "private",
    "static",
    "final",
    "abstract",
    "default",
    "synchronized",
    "native",
    "transient",
    "volatile",
    "strictfp",
    "sealed",
    "non",
];

struct Parser<'a> {
    text: &'a str,
    toks: Vec<Token>,
    i: usize,
}

impl<'a> Parser<'a> {
    fn at(&self, i: usize) -> Option<&Token> {
        self.toks.get(i)
    }

    fn word(&self, i: usize) -> Option<&'a str> {
        let t = self.toks.get(i)?;
        (t.kind == Kind::Ident).then(|| &self.text[t.start..t.end])
    }

    fn punct(&self, i: usize, c: u8) -> bool {
        self.toks.get(i).is_some_and(|t| t.kind == Kind::Punct(c))
    }

    fn slice(&self, from: usize, to: usize) -> String {
        if from >= to {
            return String::new();
        }
        let (s, e) = (self.toks[from].start, self.toks[to - 1].end);
        self.text[s..e]
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect()
    }

    /// The index past the bracket opened at `i` (`(`, `{`, `[` or `<`).
    fn skip_balanced(&self, i: usize) -> usize {
        let open = match self.toks.get(i).map(|t| t.kind) {
            Some(Kind::Punct(c)) => c,
            _ => return i + 1,
        };
        let close = match open {
            b'(' => b')',
            b'{' => b'}',
            b'[' => b']',
            b'<' => b'>',
            _ => return i + 1,
        };
        let mut depth = 0usize;
        let mut j = i;
        while j < self.toks.len() {
            match self.toks[j].kind {
                Kind::Punct(c) if c == open => depth += 1,
                Kind::Punct(c) if c == close => {
                    depth -= 1;
                    if depth == 0 {
                        return j + 1;
                    }
                }
                // A `<` never spans a statement: bail out on `;`, `{`, `}`.
                Kind::Punct(b';' | b'{' | b'}' | b'(' | b')') if open == b'<' => return j,
                _ => {}
            }
            j += 1;
        }
        j
    }

    fn qualified(&self, mut i: usize) -> (String, usize) {
        let start = i;
        while self.word(i).is_some() {
            i += 1;
            if self.punct(i, b'.') && self.word(i + 1).is_some() {
                i += 1;
            } else {
                break;
            }
        }
        (self.slice(start, i), i)
    }

    fn annotation(&mut self) -> Annotation {
        let start = self.toks[self.i].start;
        let (qname, next) = self.qualified(self.i + 1);
        self.i = next;
        let name = qname.rsplit('.').next().unwrap_or("").to_owned();
        let mut ann = Annotation {
            name,
            start,
            end: self.toks[next.saturating_sub(1)].end,
            args: Vec::new(),
            closed: true,
        };
        if self.punct(self.i, b'(') {
            self.i += 1;
            ann.closed = false;
            while let Some(t) = self.at(self.i).copied() {
                match t.kind {
                    Kind::Punct(b')') => {
                        self.i += 1;
                        ann.closed = true;
                        ann.end = t.end;
                        break;
                    }
                    Kind::Punct(b';') => break,
                    Kind::Punct(b',') => self.i += 1,
                    _ => {
                        let key = match (self.word(self.i), self.punct(self.i + 1, b'=')) {
                            (Some(k), true) => {
                                self.i += 2;
                                Some(k.to_owned())
                            }
                            _ => None,
                        };
                        let before = self.i;
                        let value = self.value();
                        ann.args.push(Arg { key, value });
                        ann.end = self.toks[self.i.saturating_sub(1).max(before)].end;
                        if self.i == before {
                            self.i += 1;
                        }
                    }
                }
            }
        }
        ann
    }

    fn value(&mut self) -> Value {
        let Some(t) = self.at(self.i).copied() else {
            return Value::Other(String::new());
        };
        match t.kind {
            Kind::Punct(b'@') => Value::Annotation(self.annotation()),
            Kind::Punct(b'{') => {
                self.i += 1;
                let mut items = Vec::new();
                while let Some(t) = self.at(self.i).copied() {
                    match t.kind {
                        Kind::Punct(b'}') => {
                            self.i += 1;
                            break;
                        }
                        Kind::Punct(b';' | b')') => break,
                        Kind::Punct(b',') => self.i += 1,
                        _ => {
                            let before = self.i;
                            items.push(self.value());
                            if self.i == before {
                                self.i += 1;
                            }
                        }
                    }
                }
                Value::Array(items)
            }
            Kind::Str { .. } | Kind::TextBlock => {
                let start = self.i;
                let mut pieces = Vec::new();
                let mut j = self.i;
                while let Some(t) = self.at(j).copied() {
                    let piece = match t.kind {
                        Kind::Str { closed } => {
                            let end = if closed { t.end - 1 } else { t.end };
                            StrValue {
                                text: self.text[t.start + 1..end].to_owned(),
                                start: t.start + 1,
                                end,
                                closed,
                            }
                        }
                        Kind::TextBlock => {
                            let closed =
                                t.end - t.start >= 6 && self.text[..t.end].ends_with("\"\"\"");
                            let end = if closed { t.end - 3 } else { t.end };
                            StrValue {
                                text: self.text[t.start + 3..end].to_owned(),
                                start: t.start + 3,
                                end,
                                closed,
                            }
                        }
                        _ => break,
                    };
                    let closed = piece.closed;
                    pieces.push(piece);
                    j += 1;
                    if closed
                        && self.punct(j, b'+')
                        && matches!(
                            self.at(j + 1).map(|t| t.kind),
                            Some(Kind::Str { .. } | Kind::TextBlock)
                        )
                    {
                        j += 1;
                    } else {
                        break;
                    }
                }
                let ends = self
                    .at(j)
                    .is_none_or(|n| matches!(n.kind, Kind::Punct(b',' | b')' | b'}' | b';')));
                if ends || pieces.last().is_some_and(|p| !p.closed) {
                    self.i = j;
                    if pieces.len() == 1 && matches!(self.toks[start].kind, Kind::Str { .. }) {
                        Value::Str(pieces.pop().unwrap())
                    } else {
                        Value::Concat(pieces)
                    }
                } else {
                    self.other()
                }
            }
            _ => self.other(),
        }
    }

    /// Any other value, as written (whitespace removed).
    fn other(&mut self) -> Value {
        let start = self.i;
        let mut depth = 0usize;
        while let Some(t) = self.at(self.i) {
            match t.kind {
                Kind::Punct(b'(' | b'{' | b'[') => depth += 1,
                Kind::Punct(b')' | b'}' | b']') if depth > 0 => depth -= 1,
                Kind::Punct(b',' | b')' | b'}' | b';') => break,
                _ => {}
            }
            self.i += 1;
        }
        Value::Other(self.slice(start, self.i))
    }

    /// Annotations and modifiers before a declaration.
    fn prefix(&mut self) -> (Vec<Annotation>, Vec<String>) {
        let (mut anns, mut mods) = (Vec::new(), Vec::new());
        loop {
            if self.punct(self.i, b'@') && self.word(self.i + 1) != Some("interface") {
                anns.push(self.annotation());
            } else if let Some(w) = self.word(self.i).filter(|w| MODIFIERS.contains(w)) {
                mods.push(w.to_owned());
                self.i += 1;
                if w == "non" && self.punct(self.i, b'-') {
                    self.i += 2; // non-sealed
                }
            } else {
                return (anns, mods);
            }
        }
    }

    /// A type: `a.b.C<D, E>[]...`; `None` when there is none here.
    fn ty(&mut self) -> Option<String> {
        let start = self.i;
        while self.punct(self.i, b'@') {
            self.annotation();
        }
        let type_start = self.i;
        self.word(self.i)?;
        let (_, mut i) = self.qualified(self.i);
        loop {
            if self.punct(i, b'<') {
                i = self.skip_balanced(i);
            } else if self.punct(i, b'.') && self.word(i + 1).is_some() {
                // `Outer<T>.Inner`
                i = self.qualified(i + 1).1;
            } else {
                break;
            }
        }
        while self.punct(i, b'[') && self.punct(i + 1, b']') {
            i += 2;
        }
        if self.punct(i, b'.') && self.punct(i + 1, b'.') && self.punct(i + 2, b'.') {
            i += 3;
        }
        if i == start {
            return None;
        }
        self.i = i;
        Some(self.slice(type_start, i))
    }

    fn params(&mut self) -> Vec<Param> {
        let mut out = Vec::new();
        if !self.punct(self.i, b'(') {
            return out;
        }
        let end = self.skip_balanced(self.i);
        self.i += 1;
        while self.i < end.saturating_sub(1) {
            if self.punct(self.i, b',') {
                self.i += 1;
                continue;
            }
            let (annotations, _) = self.prefix();
            let before = self.i;
            let ty = self.ty().unwrap_or_default();
            match self.word(self.i) {
                Some(name) if !ty.is_empty() => {
                    out.push(Param {
                        ty,
                        name: name.to_owned(),
                        name_start: self.toks[self.i].start,
                        annotations,
                    });
                    self.i += 1;
                }
                _ => {
                    if self.i == before {
                        self.i += 1;
                    }
                }
            }
            // Skip to the next parameter.
            while self.i < end.saturating_sub(1) && !self.punct(self.i, b',') {
                if self.punct(self.i, b'(') || self.punct(self.i, b'<') {
                    self.i = self.skip_balanced(self.i);
                } else {
                    self.i += 1;
                }
            }
        }
        self.i = end;
        out
    }

    /// Past a method's `throws` clause and body (or `;` / `default …;`).
    fn method_tail(&mut self) -> bool {
        while let Some(t) = self.at(self.i).copied() {
            match t.kind {
                Kind::Punct(b'{') => {
                    self.i = self.skip_balanced(self.i);
                    return true;
                }
                Kind::Punct(b';') => {
                    self.i += 1;
                    return false;
                }
                // A member without its `;` (being typed): the next one starts.
                Kind::Punct(b'@' | b'}') => return false,
                _ => self.i += 1,
            }
        }
        false
    }

    fn type_decl(
        &mut self,
        annotations: Vec<Annotation>,
        modifiers: Vec<String>,
    ) -> Option<TypeDecl> {
        let kind = if self.punct(self.i, b'@') {
            self.i += 1;
            "@interface".to_owned()
        } else {
            self.word(self.i)?.to_owned()
        };
        self.i += 1;
        let name = self.word(self.i)?.to_owned();
        let name_start = self.toks[self.i].start;
        self.i += 1;
        let mut decl = TypeDecl {
            kind,
            name,
            name_start,
            annotations,
            modifiers,
            ..TypeDecl::default()
        };
        if self.punct(self.i, b'<') {
            self.i = self.skip_balanced(self.i);
        }
        if decl.kind == "record" {
            decl.components = self.params();
        }
        while let Some(t) = self.at(self.i).copied() {
            match (t.kind, self.word(self.i)) {
                (_, Some("extends")) => {
                    self.i += 1;
                    while let Some(ty) = self.ty() {
                        decl.extends.push(ty);
                        if self.punct(self.i, b',') {
                            self.i += 1;
                        } else {
                            break;
                        }
                    }
                }
                (Kind::Punct(b'{'), _) => break,
                (Kind::Punct(b';' | b'}'), _) => return Some(decl),
                _ => self.i += 1,
            }
        }
        let body_end = self.skip_balanced(self.i).saturating_sub(1);
        self.i += 1;
        if decl.kind == "enum" {
            // The constants, up to the first `;` of the body.
            while self.i < body_end && !self.punct(self.i, b';') {
                if self.punct(self.i, b'(') || self.punct(self.i, b'{') {
                    self.i = self.skip_balanced(self.i);
                } else {
                    self.i += 1;
                }
            }
        }
        self.members(&mut decl, body_end);
        self.i = body_end + 1;
        Some(decl)
    }

    fn members(&mut self, decl: &mut TypeDecl, end: usize) {
        while self.i < end {
            let decl_start = self.toks[self.i].start;
            let (annotations, modifiers) = self.prefix();
            if self.i >= end {
                break;
            }
            let is_type = matches!(
                self.word(self.i),
                Some("class" | "interface" | "enum" | "record")
            ) || (self.punct(self.i, b'@')
                && self.word(self.i + 1) == Some("interface"));
            if is_type {
                let before = self.i;
                if let Some(t) = self.type_decl(annotations, modifiers) {
                    decl.nested.push(t);
                }
                if self.i <= before {
                    self.i = before + 1;
                }
                continue;
            }
            if self.punct(self.i, b'{') {
                self.i = self.skip_balanced(self.i);
                continue;
            }
            if self.punct(self.i, b';') {
                self.i += 1;
                continue;
            }
            if self.punct(self.i, b'<') {
                self.i = self.skip_balanced(self.i);
            }
            // A constructor: `Name(`.
            if self.word(self.i) == Some(decl.name.as_str()) && self.punct(self.i + 1, b'(') {
                let name_start = self.toks[self.i].start;
                self.i += 1;
                let params = self.params();
                let has_body = self.method_tail();
                decl.methods.push(Method {
                    name: decl.name.clone(),
                    name_start,
                    ret: None,
                    params,
                    annotations,
                    modifiers,
                    has_body,
                    decl_start,
                });
                continue;
            }
            let before = self.i;
            let Some(ty) = self.ty() else {
                self.i = before + 1;
                continue;
            };
            let Some(name) = self.word(self.i).map(str::to_owned) else {
                if self.i == before {
                    self.i += 1;
                }
                continue;
            };
            let name_start = self.toks[self.i].start;
            self.i += 1;
            if self.punct(self.i, b'(') {
                let params = self.params();
                let has_body = self.method_tail();
                decl.methods.push(Method {
                    name,
                    name_start,
                    ret: Some(ty),
                    params,
                    annotations,
                    modifiers,
                    has_body,
                    decl_start,
                });
                continue;
            }
            // Fields: `T a = …, b;`
            decl.fields.push(Field {
                name,
                name_start,
                ty: ty.clone(),
                annotations: annotations.clone(),
                modifiers: modifiers.clone(),
            });
            let mut depth = 0usize;
            while self.i < end {
                match self.toks[self.i].kind {
                    Kind::Punct(b'(' | b'{' | b'[') => depth += 1,
                    Kind::Punct(b')' | b'}' | b']') => depth = depth.saturating_sub(1),
                    Kind::Punct(b';') if depth == 0 => {
                        self.i += 1;
                        break;
                    }
                    Kind::Punct(b',') if depth == 0 => {
                        if let Some(n) = self.word(self.i + 1) {
                            decl.fields.push(Field {
                                name: n.to_owned(),
                                name_start: self.toks[self.i + 1].start,
                                ty: ty.clone(),
                                annotations: annotations.clone(),
                                modifiers: modifiers.clone(),
                            });
                        }
                    }
                    _ => {}
                }
                self.i += 1;
            }
        }
    }
}

pub fn parse(text: &str) -> JavaFile {
    let mut p = Parser {
        text,
        toks: tokenize(text),
        i: 0,
    };
    let mut file = JavaFile::default();
    while p.i < p.toks.len() {
        match p.word(p.i) {
            Some("package") => {
                let (name, next) = p.qualified(p.i + 1);
                file.package = Some(name);
                p.i = next;
                continue;
            }
            Some("import") => {
                let mut j = p.i + 1;
                let is_static = p.word(j) == Some("static");
                if is_static {
                    j += 1;
                }
                let start = j;
                while j < p.toks.len() && !p.punct(j, b';') {
                    j += 1;
                }
                if !is_static {
                    file.imports.push(p.slice(start, j));
                }
                p.i = j + 1;
                continue;
            }
            _ => {}
        }
        let before = p.i;
        let (annotations, modifiers) = p.prefix();
        let is_type = matches!(p.word(p.i), Some("class" | "interface" | "enum" | "record"))
            || (p.punct(p.i, b'@') && p.word(p.i + 1) == Some("interface"));
        if is_type {
            if let Some(t) = p.type_decl(annotations, modifiers) {
                file.types.push(t);
            }
        } else if p.i == before {
            p.i += 1;
        }
    }
    file
}

/// The simple name of a type as written: `java.util.List<Foo>` → `List`.
pub fn raw_name(ty: &str) -> &str {
    let base = ty.split(['<', '[']).next().unwrap_or(ty);
    let base = base.trim_end_matches("...");
    base.rsplit('.').next().unwrap_or(base)
}

/// `Foo<Bar>` → `Foo`, keeping a qualifier: `a.b.Foo<X>[]` → `a.b.Foo`.
pub fn erase(ty: &str) -> &str {
    ty.split(['<', '['])
        .next()
        .unwrap_or(ty)
        .trim_end_matches("...")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_mapper() {
        let src = r#"package a.b;
import org.mapstruct.*;
import java.util.List;
import static x.Y.z;

/** doc (with parens) */
@Mapper(componentModel = "spring", unmappedTargetPolicy = ReportingPolicy.IGNORE, uses = {A.class, B.class})
public interface CarMapper {
    @Mapping(target = "seats", source = "numberOfSeats")
    @Mapping(target = "x", ignore = true)
    CarDto toDto(Car car);

    @Mappings({ @Mapping(target = "a", expression = "java(foo(\"b\"))"), @Mapping(target = "b") })
    void update(CarDto dto, @MappingTarget Car car);

    default <T extends List<String>> T helper(Map<String, List<T>> m) { return null; }
    List<CarDto> all(List<Car> cars);
}
"#;
        let f = parse(src);
        assert_eq!(f.package.as_deref(), Some("a.b"));
        assert_eq!(f.imports, ["org.mapstruct.*", "java.util.List"]);
        let t = &f.types[0];
        assert_eq!(t.name, "CarMapper");
        assert_eq!(t.kind, "interface");
        let mapper = &t.annotations[0];
        assert_eq!(mapper.name, "Mapper");
        assert_eq!(
            mapper.arg("unmappedTargetPolicy"),
            Some(&Value::Other("ReportingPolicy.IGNORE".into()))
        );
        let names: Vec<_> = t
            .methods
            .iter()
            .map(|m| (m.name.as_str(), m.has_body))
            .collect();
        assert_eq!(
            names,
            [
                ("toDto", false),
                ("update", false),
                ("helper", true),
                ("all", false)
            ]
        );
        let to_dto = &t.methods[0];
        assert_eq!(to_dto.ret.as_deref(), Some("CarDto"));
        assert_eq!(to_dto.annotations.len(), 2);
        match to_dto.annotations[0].arg("source") {
            Some(Value::Str(s)) => {
                assert_eq!(s.text, "numberOfSeats");
                assert_eq!(&src[s.start..s.end], "numberOfSeats");
            }
            other => panic!("{other:?}"),
        }
        assert!(to_dto.annotations[1].is_true("ignore"));
        let update = &t.methods[1];
        assert_eq!(update.params[1].ty, "Car");
        assert!(has(&update.params[1].annotations, "MappingTarget"));
        match update.annotations[0].arg("value") {
            Some(Value::Array(items)) => assert_eq!(items.len(), 2),
            other => panic!("{other:?}"),
        }
        assert_eq!(t.methods[3].ret.as_deref(), Some("List<CarDto>"));
    }

    #[test]
    fn parses_beans_and_records() {
        let src = r#"package a;
@Data
public class Car extends Vehicle<String> implements Serializable {
    private static final long serialVersionUID = 1L;
    private String make, model;
    private final int[] seats = {1, 2};
    @Getter private Owner owner;
    public Car() {}
    public Car(String make) { this.make = make; }
    public String getMake() { return make; }
    public void setMake(String make) { this.make = make; }
    public boolean isNew() { return true; }
    static class Inner { int x; }
    enum E { A, B }
}
record Point(int x, @Nullable Integer y) {}
"#;
        let f = parse(src);
        let car = &f.types[0];
        assert_eq!(car.extends, ["Vehicle<String>"]);
        let fields: Vec<_> = car
            .fields
            .iter()
            .map(|f| (f.name.as_str(), f.ty.as_str()))
            .collect();
        assert_eq!(
            fields,
            [
                ("serialVersionUID", "long"),
                ("make", "String"),
                ("model", "String"),
                ("seats", "int[]"),
                ("owner", "Owner")
            ]
        );
        let methods: Vec<_> = car
            .methods
            .iter()
            .map(|m| (m.name.as_str(), m.ret.is_none(), m.params.len()))
            .collect();
        assert_eq!(
            methods,
            [
                ("Car", true, 0),
                ("Car", true, 1),
                ("getMake", false, 0),
                ("setMake", false, 1),
                ("isNew", false, 0)
            ]
        );
        let point = &f.types[1];
        assert_eq!(point.kind, "record");
        assert_eq!(
            point
                .components
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>(),
            ["x", "y"]
        );
    }

    #[test]
    fn tolerates_an_unterminated_string_being_typed() {
        let src = "interface M {\n    @Mapping(target = \"na\n    Foo map(Bar bar);\n}\n";
        let f = parse(src);
        let m = &f.types[0].methods;
        // The broken annotation may swallow the method, but parsing ends.
        assert!(m.len() <= 1);
    }
}

#[cfg(test)]
mod smoke {
    /// `JAVA_SMOKE_DIR=… cargo test -p java-parser smoke -- --ignored --nocapture`:
    /// parses every Java file below a folder, checking it ends quickly and
    /// finds the `@Mapper` / `@Entity` types a grep finds.
    #[test]
    #[ignore]
    fn parses_a_corpus() {
        let Ok(dir) = std::env::var("JAVA_SMOKE_DIR") else {
            return;
        };
        let (mut files, mut found, mut missed) = (0, 0, Vec::new());
        let mut stack = vec![std::path::PathBuf::from(dir)];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.extension().is_some_and(|x| x == "java") {
                    let text = std::fs::read_to_string(&p).unwrap_or_default();
                    let started = std::time::Instant::now();
                    let f = super::parse(&text);
                    assert!(started.elapsed().as_millis() < 200, "slow: {}", p.display());
                    files += 1;
                    let marked = text.lines().any(|l| {
                        let l = l.trim();
                        l == "@Mapper"
                            || l.starts_with("@Mapper(")
                            || l == "@Entity"
                            || l.starts_with("@Entity(")
                    });
                    let n = super::all_types(&f.types)
                        .iter()
                        .filter(|t| {
                            super::has(&t.annotations, "Mapper")
                                || super::has(&t.annotations, "Entity")
                        })
                        .count();
                    found += n;
                    if marked && n == 0 {
                        missed.push(p.display().to_string());
                    }
                }
            }
        }
        eprintln!("{files} files, {found} @Mapper/@Entity types, missed: {missed:#?}");
        assert!(missed.len() * 50 <= found.max(1), "{missed:#?}");
    }
}
