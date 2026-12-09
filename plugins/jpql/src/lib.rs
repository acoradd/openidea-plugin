//! JPQL / HQL support for OpenIDEA in Spring Data JPA's `@Query` (and JPA's
//! `@NamedQuery`): completion of entity names, attribute paths and named
//! parameters, Go to Definition, and errors for unknown entities, attributes
//! and parameters. Native queries are left alone.

use java_parser as java;
mod jpa;
mod jpql;

use java::{JavaFile, Method, StrValue, TypeDecl, Value};
use jpa::Attr;
use jpql::{Context, Query};
use openidea_plugin::diagnostics::DiagnosticsProvider;
use openidea_plugin::providers::{CompletionItem, CompletionKind, Document, Providers};
use openidea_plugin::text::{offset, position};
use openidea_plugin::{
    Context as PluginContext, Diagnostic, Error, Event, EventKind, Invocation, Location, Plugin,
    Position, Project, Range, Severity, TextQuery, host, register_plugin,
};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// How long a parsed file or a resolved type is reused without reading again.
const TTL: Duration = Duration::from_secs(5);
/// After Java files change, the entity list is searched again this much later,
/// in the background: editor calls never search.
const REINDEX_AFTER_MS: u32 = 3000;
/// Diagnostics stop analysing further queries past this (editor calls are cut at 500 ms).
const BUDGET: Duration = Duration::from_millis(300);
const MAX_DEPTH: usize = 6;
const SOURCE: &str = "JPQL";

type Cached = (Instant, Option<Rc<Bean>>);

pub struct Source {
    pub path: String,
    pub text: String,
    pub file: JavaFile,
}

impl Source {
    fn new(path: &str, text: String) -> Self {
        let file = java::parse(&text);
        Source {
            path: path.to_owned(),
            text,
            file,
        }
    }

    fn range(&self, (start, end): (usize, usize)) -> Range {
        Range::new(position(&self.text, start), position(&self.text, end))
    }
}

/// A persistent type with its attributes, its superclasses' included.
pub struct Bean {
    pub name: String,
    pub path: String,
    pub name_range: (usize, usize),
    pub attrs: Vec<Attr>,
    /// Its superclass is outside the project (a JAR, like Spring's
    /// `AbstractPersistable`): it may have attributes not seen here.
    pub open: bool,
}

impl Bean {
    fn attr(&self, name: &str) -> Option<&Attr> {
        self.attrs.iter().find(|a| a.name == name)
    }
}

/// Entity names of a project and their files.
#[derive(Default)]
pub struct Index {
    /// Entity name → its files (several modules can each have a `User`).
    pub entities: BTreeMap<String, Vec<String>>,
    /// False when the search hit its limit: an unknown name may exist.
    pub complete: bool,
}

/// A query string in the document: its text and where each piece comes from.
pub struct QueryText {
    pub text: String,
    /// (offset in `text`, offset in the document, length).
    pub pieces: Vec<(usize, usize, usize)>,
    pub method: Option<Method>,
    /// `countQuery`: parameters need not all be used.
    pub count: bool,
}

impl QueryText {
    fn new(strings: &[StrValue], method: Option<&Method>, count: bool) -> Self {
        let mut text = String::new();
        let mut pieces = Vec::new();
        for s in strings {
            pieces.push((text.len(), s.start, s.text.len()));
            text.push_str(&s.text);
        }
        QueryText {
            text,
            pieces,
            method: method.cloned(),
            count,
        }
    }

    fn to_doc(&self, at: usize) -> usize {
        let piece = self
            .pieces
            .iter()
            .rev()
            .find(|(v, ..)| *v <= at)
            .or(self.pieces.first());
        piece.map_or(0, |&(v, d, _)| d + (at - v.min(at)))
    }

    fn virtual_at(&self, at: usize) -> Option<usize> {
        self.pieces
            .iter()
            .find(|(_, d, len)| *d <= at && at <= d + len)
            .map(|(v, d, _)| v + (at - d))
    }

    /// Named parameters the method binds: `@Param("x")`, else the parameter's name.
    fn bound(&self) -> Vec<(String, usize, usize, bool)> {
        let Some(m) = &self.method else {
            return Vec::new();
        };
        m.params
            .iter()
            .filter(|p| {
                !["Pageable", "Sort", "Limit", "ScrollPosition"].contains(&java::raw_name(&p.ty))
            })
            .map(|p| {
                match p
                    .annotations
                    .iter()
                    .find(|a| a.name == "Param")
                    .and_then(|a| a.arg("value"))
                {
                    Some(Value::Str(s)) => (s.text.clone(), s.start, s.end, true),
                    _ => (
                        p.name.clone(),
                        p.name_start,
                        p.name_start + p.name.len(),
                        false,
                    ),
                }
            })
            .collect()
    }
}

fn strings(v: &Value) -> Vec<StrValue> {
    match v {
        Value::Str(s) => vec![s.clone()],
        Value::Concat(parts) => parts.clone(),
        _ => Vec::new(),
    }
}

fn named_queries(a: &java::Annotation, out: &mut Vec<QueryText>) {
    match a.name.as_str() {
        "NamedQuery" => {
            if let Some(v) = a.arg("query") {
                let s = strings(v);
                if !s.is_empty() {
                    out.push(QueryText::new(&s, None, false));
                }
            }
        }
        "NamedQueries" => {
            if let Some(Value::Array(items)) = a.arg("value") {
                for i in items {
                    if let Value::Annotation(a) = i {
                        named_queries(a, out);
                    }
                }
            } else if let Some(Value::Annotation(a)) = a.arg("value") {
                named_queries(a, out);
            }
        }
        _ => {}
    }
}

/// The JPQL strings of a file: `@Query` (not native) and `@NamedQuery`.
pub fn queries(src: &Source) -> Vec<QueryText> {
    let spring = src.text.contains("data.jpa.repository");
    let mut out = Vec::new();
    for t in java::all_types(&src.file.types) {
        for a in &t.annotations {
            named_queries(a, &mut out);
        }
        if !spring {
            continue;
        }
        for m in &t.methods {
            for a in m
                .annotations
                .iter()
                .filter(|a| a.name == "Query" && !a.is_true("nativeQuery"))
            {
                for (key, count) in [("value", false), ("countQuery", true)] {
                    let s = a.arg(key).map(strings).unwrap_or_default();
                    if !s.is_empty() {
                        out.push(QueryText::new(&s, Some(m), count));
                    }
                }
            }
        }
    }
    out
}

/// The document's text with a string being typed closed (`"…")`) at the cursor.
fn closed_at(text: &str, cursor: usize) -> String {
    let line_start = text[..cursor].rfind('\n').map_or(0, |i| i + 1);
    let line_end = text[cursor..].find('\n').map_or(text.len(), |i| cursor + i);
    let before = &text[line_start..cursor];
    let quotes = before.matches('"').count() - before.matches("\\\"").count();
    if quotes.is_multiple_of(2) || text[cursor..line_end].contains('"') || before.contains("\"\"\"")
    {
        return text.to_owned();
    }
    let line = &text[line_start..line_end];
    let close = if line.matches('(').count() > line.matches(')').count() {
        "\")"
    } else {
        "\""
    };
    format!("{}{close}{}", &text[..cursor], &text[cursor..])
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Finding {
    Error {
        start: usize,
        end: usize,
        message: String,
    },
    Warning {
        start: usize,
        end: usize,
        message: String,
    },
}

#[derive(Default)]
pub struct Jpql {
    sources: HashMap<String, (Instant, Rc<Source>)>,
    beans: HashMap<(String, String), Cached>,
    files: HashMap<(String, String), (Instant, Option<String>)>,
    index: HashMap<String, Rc<Index>>,
    /// A background re-index is scheduled.
    reindex_pending: bool,
}

impl Jpql {
    fn source(&mut self, project: &Project, path: &str) -> Option<Rc<Source>> {
        if let Some((at, s)) = self.sources.get(path)
            && at.elapsed() < TTL
        {
            return Some(s.clone());
        }
        let text = project.read_file(path).ok()?;
        let s = Rc::new(Source::new(path, text));
        if self.sources.len() > 1024 {
            self.sources.retain(|_, (at, _)| at.elapsed() < TTL);
        }
        self.sources
            .insert(path.to_owned(), (Instant::now(), s.clone()));
        Some(s)
    }

    /// Entity names, from a text search for `@Entity`: the name its line sets,
    /// else the file's name (the public class). A search of a large project can
    /// take long: it runs at activation and in the background, never in an
    /// editor call (those are cut at 500 ms).
    fn build_index(&mut self, project: &Project) {
        let Ok(root) = project.root() else { return };
        let query = TextQuery {
            pattern: "@Entity".into(),
            regex: false,
            case_sensitive: true,
            whole_word: false,
            include: vec!["**/*.java".into()],
            exclude: Vec::new(),
        };
        let mut idx = Index {
            complete: true,
            ..Index::default()
        };
        match project.search_text(&query, 10_000) {
            Ok(found) => {
                idx.complete = !found.limit_hit;
                for m in found.matches {
                    let line = m.line.trim_start();
                    if !(line.starts_with("@Entity") && !line.starts_with("@EntityListeners"))
                        && !line.starts_with("@jakarta.persistence.Entity")
                        && !line.starts_with("@javax.persistence.Entity")
                    {
                        continue;
                    }
                    let named = line
                        .split("name")
                        .nth(1)
                        .and_then(|r| r.split('"').nth(1))
                        .map(str::to_owned);
                    let stem = m
                        .location
                        .path
                        .rsplit(['/', '\\'])
                        .next()
                        .unwrap_or("")
                        .trim_end_matches(".java");
                    let name = named.unwrap_or_else(|| stem.to_owned());
                    let paths = idx.entities.entry(name).or_default();
                    if !paths.contains(&m.location.path) {
                        paths.push(m.location.path);
                    }
                }
            }
            Err(_) => return,
        }
        self.index.insert(root, Rc::new(idx));
    }

    /// The entity list, if built; else `None`, and a build is scheduled.
    fn index(&mut self, project: &Project) -> Option<Rc<Index>> {
        let root = project.root().ok()?;
        let idx = self.index.get(&root).cloned();
        if idx.is_none() {
            self.schedule_reindex(0);
        }
        idx
    }

    fn schedule_reindex(&mut self, after_ms: u32) {
        if !self.reindex_pending && host::schedule("reindex", after_ms).is_ok() {
            self.reindex_pending = true;
        }
    }

    fn file_of(&mut self, project: &Project, fqn: &str) -> Option<String> {
        let root = project.root().ok()?;
        let key = (root, fqn.to_owned());
        if let Some((at, path)) = self.files.get(&key)
            && at.elapsed() < TTL
        {
            return path.clone();
        }
        let glob = format!("**/{}.java", fqn.replace('.', "/"));
        let path = project
            .find_files(&glob, 1)
            .ok()
            .and_then(|p| p.into_iter().next());
        self.files.insert(key, (Instant::now(), path.clone()));
        path
    }

    /// The declaration of `ty` as named in `ctx`, and its file.
    fn declaration(
        &mut self,
        project: &Project,
        ctx: &Source,
        ty: &str,
    ) -> Option<(Rc<Source>, TypeDecl)> {
        let erased = java::erase(ty);
        let simple = java::raw_name(ty);
        if simple.is_empty()
            || !simple
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '$')
        {
            return None;
        }
        if let Some((outer, _)) = erased.rsplit_once('.')
            && outer
                .rsplit('.')
                .next()
                .is_some_and(|o| o.starts_with(char::is_uppercase))
        {
            let (src, decl) = self.declaration(project, ctx, outer)?;
            let inner = java::find_type(&decl.nested, simple)?.clone();
            return Some((src, inner));
        }
        if let Some(t) = java::find_type(&ctx.file.types, simple) {
            let own = Source {
                path: ctx.path.clone(),
                text: ctx.text.clone(),
                file: ctx.file.clone(),
            };
            return Some((Rc::new(own), t.clone()));
        }
        let mut candidates = Vec::new();
        if erased.contains('.') {
            candidates.push(erased.to_owned());
        }
        for import in &ctx.file.imports {
            if import.rsplit('.').next() == Some(simple) {
                candidates.push(import.clone());
            }
        }
        candidates.push(match &ctx.file.package {
            Some(p) => format!("{p}.{simple}"),
            None => simple.to_owned(),
        });
        for import in &ctx.file.imports {
            if let Some(pkg) = import.strip_suffix(".*")
                && !pkg.starts_with("java.")
            {
                candidates.push(format!("{pkg}.{simple}"));
            }
        }
        let mut found = candidates
            .into_iter()
            .find_map(|fqn| self.file_of(project, &fqn));
        if found.is_none() {
            let any = project
                .find_files(&format!("**/{simple}.java"), 2)
                .unwrap_or_default();
            if any.len() == 1 {
                found = any.into_iter().next();
            }
        }
        let src = self.source(project, &found?)?;
        let decl = java::find_type(&src.file.types, simple)?.clone();
        Some((src, decl))
    }

    fn bean_from(
        &mut self,
        project: &Project,
        src: &Rc<Source>,
        decl: &TypeDecl,
        depth: usize,
    ) -> Bean {
        let mut attrs = jpa::own_attrs(decl, &src.path);
        let mut open = false;
        if let Some(sup) = decl.extends.first() {
            match self.declaration(project, src, sup) {
                Some((psrc, pdecl)) if depth < MAX_DEPTH && jpa::is_persistent(&pdecl) => {
                    let parent = self.bean_from(project, &psrc, &pdecl, depth + 1);
                    open = parent.open;
                    for a in parent.attrs {
                        if !attrs.iter().any(|e| e.name == a.name) {
                            attrs.push(a);
                        }
                    }
                }
                Some(_) => {}
                None => open = true,
            }
        }
        Bean {
            name: decl.name.clone(),
            path: src.path.clone(),
            name_range: (decl.name_start, decl.name_start + decl.name.len()),
            attrs,
            open,
        }
    }

    /// The persistent type `ty` names in the file `ctx_path`.
    fn bean(&mut self, project: &Project, ctx_path: &str, ty: &str) -> Option<Rc<Bean>> {
        let key = (ctx_path.to_owned(), java::erase(ty).to_owned());
        if let Some((at, b)) = self.beans.get(&key)
            && at.elapsed() < TTL
        {
            return b.clone();
        }
        let bean = (|| {
            let ctx = self.source(project, ctx_path)?;
            let (src, decl) = self.declaration(project, &ctx, ty)?;
            jpa::is_persistent(&decl).then(|| Rc::new(self.bean_from(project, &src, &decl, 0)))
        })();
        self.beans.insert(key, (Instant::now(), bean.clone()));
        bean
    }

    /// The entity `name`; with several, the one whose file is closest to `near`.
    fn entity(&mut self, project: &Project, name: &str, near: &str) -> Option<Rc<Bean>> {
        let common = |p: &str| {
            p.bytes()
                .zip(near.bytes())
                .take_while(|(a, b)| a == b)
                .count()
        };
        let path = match self.index(project) {
            Some(index) => index
                .entities
                .get(name)?
                .iter()
                .max_by_key(|p| common(p))?
                .clone(),
            // Not indexed yet: the file named like the entity, if there is one.
            None => {
                let found = project.find_files(&format!("**/{name}.java"), 2).ok()?;
                if found.len() != 1 {
                    return None;
                }
                found.into_iter().next()?
            }
        };
        let key = (path.clone(), format!("@{name}"));
        if let Some((at, b)) = self.beans.get(&key)
            && at.elapsed() < TTL
        {
            return b.clone();
        }
        let bean = (|| {
            let src = self.source(project, &path)?;
            let all = java::all_types(&src.file.types);
            let decl = all
                .iter()
                .find(|t| jpa::entity_name(t).as_deref() == Some(name))
                .or_else(|| all.iter().find(|t| jpa::entity_name(t).is_some()))
                .map(|t| (*t).clone())?;
            Some(Rc::new(self.bean_from(project, &src, &decl, 0)))
        })();
        self.beans.insert(key, (Instant::now(), bean.clone()));
        bean
    }

    fn of_attr(&mut self, project: &Project, attr: &Attr) -> Option<Rc<Bean>> {
        self.bean(project, &attr.path.clone(), &attr.ty.clone())
    }

    /// The type an alias stands for.
    fn alias_bean(
        &mut self,
        project: &Project,
        q: &Query,
        alias: &str,
        near: &str,
        depth: usize,
    ) -> Option<Rc<Bean>> {
        if depth > MAX_DEPTH {
            return None;
        }
        match &q.alias(alias)?.source {
            jpql::Source::Entity(n) => self.entity(project, &n.text.clone(), near),
            jpql::Source::Path(segments) => {
                let segments = segments.clone();
                let mut bean = self.alias_bean(project, q, &segments[0].text, near, depth + 1)?;
                for s in &segments[1..] {
                    let attr = bean.attr(&s.text)?.clone();
                    bean = self.of_attr(project, &attr)?;
                }
                Some(bean)
            }
        }
    }

    fn analyze(&mut self, project: &Project, src: &Source) -> Vec<Finding> {
        let mut out = Vec::new();
        let started = Instant::now();
        for qt in queries(src) {
            if started.elapsed() > BUDGET {
                break;
            }
            let q = jpql::analyze(&qt.text);
            let range = |s: usize, e: usize| (qt.to_doc(s), qt.to_doc(s) + (e - s));
            if let Some(index) = self.index(project).filter(|i| i.complete) {
                for e in &q.entities {
                    if !index.entities.contains_key(&e.text) {
                        let (start, end) = range(e.start, e.end);
                        out.push(Finding::Error {
                            start,
                            end,
                            message: format!("Entité JPA inconnue « {} ».", e.text),
                        });
                    }
                }
            }
            for p in &q.paths {
                let Some(mut bean) = self.alias_bean(project, &q, &p[0].text, &src.path, 0) else {
                    continue;
                };
                for (n, seg) in p.iter().enumerate().skip(1) {
                    let Some(attr) = bean.attr(&seg.text).cloned() else {
                        if bean.open {
                            break;
                        }
                        let (start, end) = range(seg.start, seg.end);
                        out.push(Finding::Error {
                            start,
                            end,
                            message: format!(
                                "Attribut inconnu « {} » dans {}.",
                                seg.text, bean.name
                            ),
                        });
                        break;
                    };
                    if n + 1 == p.len() {
                        break;
                    }
                    let Some(next) = self.of_attr(project, &attr) else {
                        break;
                    };
                    bean = next;
                }
            }
            if qt.method.is_some() && !qt.text.contains("#{") {
                let bound = qt.bound();
                for p in &q.params {
                    if !bound.iter().any(|(name, ..)| *name == p.text) {
                        let (start, end) = range(p.start, p.end);
                        let names: Vec<&str> = bound.iter().map(|(n, ..)| n.as_str()).collect();
                        let known = if names.is_empty() {
                            "aucun".to_owned()
                        } else {
                            names.join(", ")
                        };
                        out.push(Finding::Error {
                            start,
                            end,
                            message: format!(
                                "Paramètre inconnu « :{} ». Paramètres de la méthode : {known}.",
                                p.text
                            ),
                        });
                    }
                }
                if !qt.count {
                    for (name, start, end, annotated) in bound {
                        if annotated && !q.params.iter().any(|p| p.text == name) {
                            out.push(Finding::Warning {
                                start,
                                end,
                                message: format!(
                                    "@Param(\"{name}\") n'est pas utilisé dans la requête."
                                ),
                            });
                        }
                    }
                }
            }
        }
        out
    }

    fn location(
        &mut self,
        project: &Project,
        path: &str,
        range: (usize, usize),
    ) -> Option<Location> {
        let src = self.source(project, path)?;
        Some(Location {
            path: path.to_owned(),
            range: src.range(range),
        })
    }
}

fn item(
    label: &str,
    kind: CompletionKind,
    detail: Option<String>,
    sort: &str,
    replace: Range,
) -> CompletionItem {
    CompletionItem {
        replace: Some(replace),
        detail,
        sort_text: Some(format!("{sort}{label}")),
        ..CompletionItem::new(label, kind)
    }
}

impl Providers for Jpql {
    fn completion(
        &mut self,
        doc: &Document,
        at: Position,
        _trigger: Option<&str>,
    ) -> Vec<CompletionItem> {
        if doc.language != "java"
            || !(doc.text.contains("@Query") || doc.text.contains("NamedQuer"))
        {
            return Vec::new();
        }
        let Some(cursor) = offset(&doc.text, at) else {
            return Vec::new();
        };
        let Some(project) = host::project_of(&doc.path) else {
            return Vec::new();
        };
        let src = Source::new(&doc.path, closed_at(&doc.text, cursor));
        let Some((qt, v)) = queries(&src)
            .into_iter()
            .find_map(|qt| qt.virtual_at(cursor).map(|v| (qt, v)))
        else {
            return Vec::new();
        };
        let q = jpql::analyze(&qt.text);
        let (ctx, partial) = jpql::context(&qt.text[..v]);
        let Some(start) = at
            .character
            .checked_sub(partial.encode_utf16().count() as u32)
        else {
            return Vec::new();
        };
        let replace = Range::new(Position::new(at.line, start), at);
        let mut items = Vec::new();
        let aliases = |items: &mut Vec<CompletionItem>| {
            for a in &q.aliases {
                let detail = match &a.source {
                    jpql::Source::Entity(n) => n.text.clone(),
                    jpql::Source::Path(p) => p
                        .iter()
                        .map(|s| s.text.as_str())
                        .collect::<Vec<_>>()
                        .join("."),
                };
                items.push(item(
                    &a.name.text,
                    CompletionKind::Variable,
                    Some(detail),
                    "0",
                    replace,
                ));
            }
        };
        match ctx {
            Context::Attribute(segments) => {
                let Some(mut bean) = self.alias_bean(&project, &q, &segments[0], &doc.path, 0)
                else {
                    return items;
                };
                for s in &segments[1..] {
                    let Some(attr) = bean.attr(s).cloned() else {
                        return items;
                    };
                    let Some(next) = self.of_attr(&project, &attr) else {
                        return items;
                    };
                    bean = next;
                }
                for a in &bean.attrs {
                    let detail = if a.collection {
                        format!("{}[]", a.ty)
                    } else {
                        a.ty.clone()
                    };
                    items.push(item(
                        &a.name,
                        CompletionKind::Field,
                        Some(detail),
                        "1",
                        replace,
                    ));
                }
            }
            Context::Entity { join } => {
                if join {
                    aliases(&mut items);
                }
                if let Some(index) = self.index(&project) {
                    for name in index.entities.keys() {
                        items.push(item(
                            name,
                            CompletionKind::Class,
                            Some("@Entity".into()),
                            "1",
                            replace,
                        ));
                    }
                }
            }
            Context::Parameter => {
                for (name, _, _, _) in qt.bound() {
                    items.push(item(
                        &name,
                        CompletionKind::Variable,
                        Some("@Param".into()),
                        "0",
                        replace,
                    ));
                }
            }
            Context::Alias => aliases(&mut items),
        }
        items
    }

    fn definition(&mut self, doc: &Document, at: Position) -> Vec<Location> {
        if doc.language != "java"
            || !(doc.text.contains("@Query") || doc.text.contains("NamedQuer"))
        {
            return Vec::new();
        }
        let Some(cursor) = offset(&doc.text, at) else {
            return Vec::new();
        };
        let Some(project) = host::project_of(&doc.path) else {
            return Vec::new();
        };
        let src = Source::new(&doc.path, doc.text.clone());
        let Some((qt, v)) = queries(&src)
            .into_iter()
            .find_map(|qt| qt.virtual_at(cursor).map(|v| (qt, v)))
        else {
            return Vec::new();
        };
        let q = jpql::analyze(&qt.text);
        let within = |n: &jpql::Name| n.start <= v && v <= n.end;
        // A parameter: the method's parameter.
        if let Some(p) = q.params.iter().find(|p| within(p) || p.start == v + 1) {
            let target = qt.bound().into_iter().find(|(n, ..)| *n == p.text);
            return target
                .map(|(_, s, e, _)| Location {
                    path: doc.path.clone(),
                    range: src.range((s, e)),
                })
                .into_iter()
                .collect();
        }
        // A path segment: the attribute.
        for p in &q.paths {
            let Some(n) = p.iter().position(within) else {
                continue;
            };
            if n == 0 {
                break;
            }
            let Some(mut bean) = self.alias_bean(&project, &q, &p[0].text, &doc.path, 0) else {
                return Vec::new();
            };
            for (i, seg) in p.iter().enumerate().skip(1) {
                let Some(attr) = bean.attr(&seg.text).cloned() else {
                    return Vec::new();
                };
                if i == n {
                    return self
                        .location(&project, &attr.path, attr.range)
                        .into_iter()
                        .collect();
                }
                let Some(next) = self.of_attr(&project, &attr) else {
                    return Vec::new();
                };
                bean = next;
            }
        }
        // An entity name: its class.
        if let Some(e) = q.entities.iter().find(|e| within(e))
            && let Some(bean) = self.entity(&project, &e.text, &doc.path)
        {
            return self
                .location(&project, &bean.path.clone(), bean.name_range)
                .into_iter()
                .collect();
        }
        // An alias: where the query declares it.
        let toks = jpql::lex(&qt.text);
        if let Some(t) = toks
            .iter()
            .find(|t| t.kind == jpql::K::Ident && t.start <= v && v <= t.end)
            && let Some(a) = q.alias(&qt.text[t.start..t.end])
        {
            let s = qt.to_doc(a.name.start);
            return vec![Location {
                path: doc.path.clone(),
                range: src.range((s, s + a.name.text.len())),
            }];
        }
        Vec::new()
    }
}

impl DiagnosticsProvider for Jpql {
    fn diagnostics(&mut self, doc: &Document) -> Vec<Diagnostic> {
        if doc.language != "java"
            || !(doc.text.contains("@Query") || doc.text.contains("NamedQuer"))
        {
            return Vec::new();
        }
        let Some(project) = host::project_of(&doc.path) else {
            return Vec::new();
        };
        let src = Source::new(&doc.path, doc.text.clone());
        self.analyze(&project, &src)
            .into_iter()
            .map(|f| {
                let (start, end, message, severity) = match f {
                    Finding::Error {
                        start,
                        end,
                        message,
                    } => (start, end, message, Severity::Error),
                    Finding::Warning {
                        start,
                        end,
                        message,
                    } => (start, end, message, Severity::Warning),
                };
                let mut d = Diagnostic::new(src.range((start, end)), severity, message);
                d.source = Some(SOURCE.into());
                d
            })
            .collect()
    }
}

impl Plugin for Jpql {
    fn activate(&mut self, _ctx: &PluginContext) -> Result<(), Error> {
        let _ = host::subscribe_paths(EventKind::FilesChanged.name(), &["**/*.java"]);
        // The search runs right after, as a scheduled call: activation stays quick.
        self.schedule_reindex(0);
        Ok(())
    }

    fn handle_events(&mut self, events: &[Event], _ctx: &Invocation) {
        for e in events {
            match e {
                Event::FilesChanged(f) => {
                    for path in f.created.iter().chain(&f.modified).chain(&f.removed) {
                        self.sources.remove(path);
                    }
                    self.beans.clear();
                    self.files.clear();
                    self.schedule_reindex(REINDEX_AFTER_MS);
                }
                Event::Scheduled => {
                    self.reindex_pending = false;
                    for p in host::projects().unwrap_or_default() {
                        self.build_index(&p);
                    }
                }
                _ => {}
            }
        }
    }

    fn run_command(
        &mut self,
        id: &str,
        _ctx: &Invocation,
        _arg: Option<&str>,
    ) -> Result<Option<String>, Error> {
        Err(Error::NotFound(format!("command {id}")))
    }
}

register_plugin!(Jpql, providers, diagnostics);

#[cfg(test)]
mod tests;
