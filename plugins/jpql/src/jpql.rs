//! A lenient JPQL / HQL reader: identification variables (aliases), entity
//! names in FROM / JOIN / UPDATE, attribute paths and named parameters. Not a
//! parser: it finds what completion and checks need, and nothing breaks on a
//! query being typed. Offsets are byte offsets into the query text.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum K {
    Ident,
    /// `:name` (offsets include the colon).
    Param,
    Positional,
    Str,
    Num,
    Punct(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tok {
    pub kind: K,
    pub start: usize,
    pub end: usize,
}

fn ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

pub fn lex(q: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut it = q.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        let tok = if c.is_whitespace() {
            continue;
        } else if c == '\'' {
            // 'it''s'
            let mut end = q.len();
            while let Some((j, d)) = it.next() {
                if d == '\'' {
                    if it.peek().is_some_and(|(_, n)| *n == '\'') {
                        it.next();
                        continue;
                    }
                    end = j + 1;
                    break;
                }
            }
            Tok {
                kind: K::Str,
                start: i,
                end,
            }
        } else if c == ':'
            && it
                .peek()
                .is_some_and(|(_, n)| n.is_alphabetic() || *n == '_')
        {
            let mut end = q.len();
            while let Some(&(j, d)) = it.peek() {
                if !ident_char(d) {
                    end = j;
                    break;
                }
                it.next();
            }
            Tok {
                kind: K::Param,
                start: i,
                end,
            }
        } else if c == '?' && it.peek().is_some_and(|(_, n)| n.is_ascii_digit()) {
            let mut end = q.len();
            while let Some(&(j, d)) = it.peek() {
                if !d.is_ascii_digit() {
                    end = j;
                    break;
                }
                it.next();
            }
            Tok {
                kind: K::Positional,
                start: i,
                end,
            }
        } else if c.is_ascii_digit() {
            let mut end = q.len();
            while let Some(&(j, d)) = it.peek() {
                if !(d.is_ascii_alphanumeric() || d == '.' || d == '_') {
                    end = j;
                    break;
                }
                it.next();
            }
            Tok {
                kind: K::Num,
                start: i,
                end,
            }
        } else if c.is_alphabetic() || c == '_' || c == '$' {
            let mut end = q.len();
            while let Some(&(j, d)) = it.peek() {
                if !ident_char(d) {
                    end = j;
                    break;
                }
                it.next();
            }
            Tok {
                kind: K::Ident,
                start: i,
                end,
            }
        } else if c.is_ascii() {
            Tok {
                kind: K::Punct(c as u8),
                start: i,
                end: i + 1,
            }
        } else {
            continue;
        };
        out.push(tok);
    }
    out
}

/// A name with its byte range in the query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Name {
    pub text: String,
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// `FROM Contrat c`
    Entity(Name),
    /// `JOIN c.avenants a`: the path, its first segment an alias.
    Path(Vec<Name>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alias {
    pub name: Name,
    pub source: Source,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    pub aliases: Vec<Alias>,
    /// Entity names written in FROM / JOIN / UPDATE.
    pub entities: Vec<Name>,
    /// `alias.attr.attr` paths, first segment an alias.
    pub paths: Vec<Vec<Name>>,
    /// Named parameters, without their colon.
    pub params: Vec<Name>,
    /// Whether the end of the text is inside a FROM clause (after `,` an entity comes).
    pub in_from: bool,
}

impl Query {
    pub fn alias(&self, name: &str) -> Option<&Alias> {
        self.aliases
            .iter()
            .find(|a| a.name.text.eq_ignore_ascii_case(name))
    }
}

/// Words that end a FROM / JOIN item: never an alias.
const CLAUSE: [&str; 22] = [
    "WHERE",
    "JOIN",
    "LEFT",
    "RIGHT",
    "INNER",
    "OUTER",
    "CROSS",
    "FULL",
    "ON",
    "WITH",
    "GROUP",
    "ORDER",
    "HAVING",
    "SET",
    "UNION",
    "FETCH",
    "SELECT",
    "FROM",
    "AS",
    "INTERSECT",
    "EXCEPT",
    "LIMIT",
];

fn upper(q: &str, t: &Tok) -> String {
    q[t.start..t.end].to_ascii_uppercase()
}

fn name(q: &str, t: &Tok) -> Name {
    Name {
        text: q[t.start..t.end].to_owned(),
        start: t.start,
        end: t.end,
    }
}

/// `a.b.c` from token `i`: (segments, index past it).
fn path(q: &str, toks: &[Tok], mut i: usize) -> (Vec<Name>, usize) {
    let mut out = Vec::new();
    while toks.get(i).is_some_and(|t| t.kind == K::Ident) {
        out.push(name(q, &toks[i]));
        i += 1;
        if toks.get(i).is_some_and(|t| t.kind == K::Punct(b'.'))
            && toks.get(i + 1).is_some_and(|t| t.kind == K::Ident)
        {
            i += 1;
        } else {
            break;
        }
    }
    (out, i)
}

pub fn analyze(q: &str) -> Query {
    let toks = lex(q);
    let mut out = Query::default();
    // Paren depth, and the depth of the FROM clause being read.
    let mut depth = 0usize;
    let mut from: Option<usize> = None;
    let mut i = 0;
    while i < toks.len() {
        let t = toks[i];
        let decl_at = match t.kind {
            K::Ident => match upper(q, &t).as_str() {
                "FROM" | "UPDATE" => {
                    from = Some(depth);
                    Some(i + 1)
                }
                "JOIN" => {
                    from = Some(depth);
                    let next = toks
                        .get(i + 1)
                        .filter(|n| upper(q, n) == "FETCH")
                        .map_or(i + 1, |_| i + 2);
                    Some(next)
                }
                "WHERE" | "GROUP" | "ORDER" | "HAVING" | "SET" | "SELECT" | "UNION"
                    if from == Some(depth) =>
                {
                    from = None;
                    None
                }
                _ => None,
            },
            K::Punct(b',') if from == Some(depth) => Some(i + 1),
            K::Punct(b'(') => {
                depth += 1;
                None
            }
            K::Punct(b')') => {
                depth = depth.saturating_sub(1);
                if from.is_some_and(|f| f > depth) {
                    from = None;
                }
                None
            }
            K::Param => {
                out.params.push(Name {
                    text: q[t.start + 1..t.end].to_owned(),
                    start: t.start + 1,
                    end: t.end,
                });
                None
            }
            _ => None,
        };
        let Some(at) = decl_at else {
            i += 1;
            continue;
        };
        let (segments, mut next) = path(q, &toks, at);
        if segments.is_empty() {
            i = at.max(i + 1);
            continue;
        }
        if toks
            .get(next)
            .is_some_and(|t| t.kind == K::Ident && upper(q, t) == "AS")
        {
            next += 1;
        }
        let alias = toks
            .get(next)
            .filter(|t| t.kind == K::Ident && !CLAUSE.contains(&upper(q, t).as_str()))
            .map(|t| name(q, t));
        let source = if segments.len() > 1 && out.alias(&segments[0].text).is_some() {
            Some(Source::Path(segments))
        } else if segments.len() == 1 && out.alias(&segments[0].text).is_none() {
            out.entities.push(segments[0].clone());
            Some(Source::Entity(segments[0].clone()))
        } else {
            None
        };
        if let (Some(name), Some(source)) = (alias.clone(), source) {
            out.aliases.push(Alias { name, source });
        }
        i = if alias.is_some() {
            next + 1
        } else {
            next.max(i + 1)
        };
    }
    out.in_from = from == Some(depth);
    // Paths: `alias.x.y` anywhere (select, where, join, order by…).
    let mut i = 0;
    while i < toks.len() {
        let after_dot = i > 0 && toks[i - 1].kind == K::Punct(b'.');
        if toks[i].kind == K::Ident
            && !after_dot
            && toks.get(i + 1).is_some_and(|t| t.kind == K::Punct(b'.'))
        {
            let (segments, next) = path(q, &toks, i);
            if segments.len() > 1 && out.alias(&segments[0].text).is_some() {
                out.paths.push(segments);
            }
            i = next.max(i + 1);
        } else {
            i += 1;
        }
    }
    out
}

/// What can come at the end of `before` (the query text up to the cursor).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Context {
    /// Attributes of the path's type: `c.client.` → [c, client].
    Attribute(Vec<String>),
    /// An entity name (FROM, UPDATE, a `,` in FROM, JOIN).
    Entity {
        join: bool,
    },
    Parameter,
    /// Anywhere else: an alias.
    Alias,
}

/// The completion context at the end of `before`, and the identifier being typed.
pub fn context(before: &str) -> (Context, &str) {
    let partial_start = before
        .char_indices()
        .rev()
        .take_while(|(_, c)| ident_char(*c))
        .last()
        .map_or(before.len(), |(i, _)| i);
    let partial = &before[partial_start..];
    let head = &before[..partial_start];
    if head.ends_with(':') {
        return (Context::Parameter, partial);
    }
    if head.ends_with('.') {
        let toks = lex(head);
        let mut segments = Vec::new();
        let mut i = toks.len();
        // Walk back over `ident .` pairs.
        while i >= 2 && toks[i - 1].kind == K::Punct(b'.') && toks[i - 2].kind == K::Ident {
            segments.push(head[toks[i - 2].start..toks[i - 2].end].to_owned());
            i -= 2;
        }
        segments.reverse();
        if !segments.is_empty() {
            return (Context::Attribute(segments), partial);
        }
    }
    let toks = lex(head);
    let ctx = match toks.last() {
        Some(t) if t.kind == K::Ident => match upper(head, t).as_str() {
            "FROM" | "UPDATE" => Context::Entity { join: false },
            "JOIN" | "FETCH" => Context::Entity { join: true },
            _ => Context::Alias,
        },
        Some(t) if t.kind == K::Punct(b',') && analyze(head).in_from => {
            Context::Entity { join: false }
        }
        _ => Context::Alias,
    };
    (ctx, partial)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(names: &[Name]) -> Vec<&str> {
        names.iter().map(|n| n.text.as_str()).collect()
    }

    #[test]
    fn finds_aliases_entities_paths_and_params() {
        let q = "select distinct c from Contrat c left join fetch c.avenants av join Client cl on cl.id = c.client.id, \
                 Garantie g where c.statut in :statuts and av.dateEffet >= :date and g.code = 'it''s' order by c.id";
        let a = analyze(q);
        let aliases: Vec<_> = a.aliases.iter().map(|a| a.name.text.as_str()).collect();
        assert_eq!(aliases, ["c", "av", "cl", "g"]);
        assert_eq!(texts(&a.entities), ["Contrat", "Client", "Garantie"]);
        assert!(matches!(&a.aliases[1].source, Source::Path(p) if texts(p) == ["c", "avenants"]));
        let paths: Vec<Vec<&str>> = a.paths.iter().map(|p| texts(p)).collect();
        assert_eq!(
            paths,
            [
                vec!["c", "avenants"],
                vec!["cl", "id"],
                vec!["c", "client", "id"],
                vec!["c", "statut"],
                vec!["av", "dateEffet"],
                vec!["g", "code"],
                vec!["c", "id"]
            ]
        );
        assert_eq!(texts(&a.params), ["statuts", "date"]);
        assert_eq!(&q[a.params[0].start..a.params[0].end], "statuts");
    }

    #[test]
    fn update_delete_and_subqueries() {
        let a = analyze(
            "update Contrat c set c.statut = :s where c.id in (select x.id from Avenant x)",
        );
        assert_eq!(texts(&a.entities), ["Contrat", "Avenant"]);
        assert_eq!(a.aliases.len(), 2);
        let a = analyze("DELETE FROM Contrat AS c WHERE c.id = ?1");
        assert_eq!(a.aliases[0].name.text, "c");
        assert!(a.params.is_empty());
        let a = analyze("select new fr.acme.Dto(c.id) from Contrat c");
        assert_eq!(texts(&a.entities), ["Contrat"]);
        assert_eq!(a.paths.len(), 1);
    }

    #[test]
    fn completion_contexts() {
        assert_eq!(
            context("select c from Con"),
            (Context::Entity { join: false }, "Con")
        );
        assert_eq!(
            context("select c from Contrat c join "),
            (Context::Entity { join: true }, "")
        );
        assert_eq!(
            context("select c from Contrat c, "),
            (Context::Entity { join: false }, "")
        );
        assert_eq!(
            context("select c from Contrat c where c.client.no"),
            (Context::Attribute(vec!["c".into(), "client".into()]), "no")
        );
        assert_eq!(
            context("select c from Contrat c where c.id = :i"),
            (Context::Parameter, "i")
        );
        assert_eq!(
            context("select c from Contrat c where "),
            (Context::Alias, "")
        );
        assert_eq!(
            context("select c from Contrat c where c.id = 1 and x"),
            (Context::Alias, "x")
        );
    }
}
