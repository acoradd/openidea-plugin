//! MapStruct support for OpenIDEA: in `@Mapping(target = "…", source = "…")`
//! completion of property names (nested paths too) and Go to Definition, plus
//! warnings for unmapped target properties and unknown property names, with a
//! quick fix that ignores the unmapped ones.

use java_parser as java;
mod model;

use java::{JavaFile, StrValue, TypeDecl};
use model::{MappingMethod, Policy, Prop, is_bean, mapper_types, mapping_methods};
use openidea_plugin::diagnostics::DiagnosticsProvider;
use openidea_plugin::providers::{CodeAction, CompletionItem, CompletionKind, Document, Providers};
use openidea_plugin::text::{offset, position};
use openidea_plugin::{
    Diagnostic, Error, Invocation, Location, Plugin, Position, Project, Range, Severity, TextEdit,
    host, register_plugin,
};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// How long a parsed file or a resolved type is reused without reading again.
const TTL: Duration = Duration::from_secs(5);
/// Supertypes followed when collecting properties.
const MAX_DEPTH: usize = 6;
/// Diagnostics stop analysing further methods past this (editor calls are cut at 500 ms).
const BUDGET: Duration = Duration::from_millis(300);
const SOURCE: &str = "MapStruct";

type Cached<T> = (Instant, Option<Rc<T>>);

/// A parsed Java file.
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

/// A type with all the properties MapStruct sees on it.
pub struct Bean {
    pub name: String,
    pub props: Vec<Prop>,
}

impl Bean {
    fn prop(&self, name: &str) -> Option<&Prop> {
        self.props.iter().find(|p| p.name == name)
    }
}

/// Something found in a mapper.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Finding {
    Unmapped {
        name_start: usize,
        name_end: usize,
        decl_start: usize,
        props: Vec<String>,
        policy: Policy,
    },
    Unknown {
        start: usize,
        end: usize,
        message: String,
    },
}

#[derive(Default)]
pub struct MapStruct {
    sources: HashMap<String, (Instant, Rc<Source>)>,
    /// (file the type is named in, type as written) → the bean.
    beans: HashMap<(String, String), Cached<Bean>>,
    /// (project root, qualified name) → its file.
    files: HashMap<(String, String), (Instant, Option<String>)>,
}

impl MapStruct {
    fn source(&mut self, project: &Project, path: &str) -> Option<Rc<Source>> {
        if let Some((at, s)) = self.sources.get(path)
            && at.elapsed() < TTL
        {
            return Some(s.clone());
        }
        let text = project.read_file(path).ok()?;
        let s = Rc::new(Source::new(path, text));
        if self.sources.len() > 512 {
            self.sources.retain(|_, (at, _)| at.elapsed() < TTL);
        }
        self.sources
            .insert(path.to_owned(), (Instant::now(), s.clone()));
        Some(s)
    }

    /// The file declaring top-level type `fqn` (`a.b.Car`).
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
        // `Outer.Inner`: a member type of a type in sight.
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
                && pkg != "org.mapstruct"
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

    /// The bean `ty` names in `ctx`, its supertypes' properties included.
    fn bean(&mut self, project: &Project, ctx: &Source, ty: &str) -> Option<Rc<Bean>> {
        self.bean_at(project, ctx, ty, 0)
    }

    fn bean_at(
        &mut self,
        project: &Project,
        ctx: &Source,
        ty: &str,
        depth: usize,
    ) -> Option<Rc<Bean>> {
        if depth > MAX_DEPTH || !is_bean(ty) {
            return None;
        }
        let key = (ctx.path.clone(), java::erase(ty).to_owned());
        if let Some((at, b)) = self.beans.get(&key)
            && at.elapsed() < TTL
        {
            return b.clone();
        }
        let bean = self.load_bean(project, ctx, ty, depth).map(Rc::new);
        if self.beans.len() > 1024 {
            self.beans.retain(|_, (at, _)| at.elapsed() < TTL);
        }
        self.beans.insert(key, (Instant::now(), bean.clone()));
        bean
    }

    fn load_bean(
        &mut self,
        project: &Project,
        ctx: &Source,
        ty: &str,
        depth: usize,
    ) -> Option<Bean> {
        let (src, decl) = self.declaration(project, ctx, ty)?;
        let decl = &decl;
        let mut props = model::own_props(decl, &src.path);
        if decl.kind == "class"
            && let Some(sup) = decl.extends.first()
            && let Some(parent) = self.bean_at(project, &src, sup, depth + 1)
        {
            for p in &parent.props {
                model::merge(&mut props, p.clone());
            }
        }
        Some(Bean {
            name: decl.name.clone(),
            props,
        })
    }

    /// The bean a property's type names, resolved in the file declaring it.
    fn bean_of_prop(&mut self, project: &Project, prop: &Prop) -> Option<Rc<Bean>> {
        let ty = prop.ty.clone()?;
        let src = self.source(project, &prop.path)?;
        self.bean(project, &src, &ty)
    }

    /// `unmappedTargetPolicy` for a mapper: its own, its config's, else WARN.
    fn policy(&mut self, project: &Project, ctx: &Source, mapper: &java::Annotation) -> Policy {
        if let Some(p) = model::policy_of(mapper) {
            return p;
        }
        if let Some(config) = model::config_of(mapper)
            && let Some((_, decl)) = self.declaration(project, ctx, &config)
            && let Some(a) = decl.annotations.iter().find(|a| a.name == "MapperConfig")
            && let Some(p) = model::policy_of(a)
        {
            return p;
        }
        Policy::Warn
    }

    fn analyze(&mut self, project: &Project, src: &Source) -> Vec<Finding> {
        let mut out = Vec::new();
        let started = Instant::now();
        for t in mapper_types(&src.file) {
            let Some(mapper) = t.annotations.iter().find(|a| a.name == "Mapper") else {
                continue;
            };
            let policy = self.policy(project, src, mapper);
            for mm in mapping_methods(t) {
                if started.elapsed() > BUDGET {
                    break;
                }
                if !mm.generated || mm.sources.is_empty() {
                    continue;
                }
                let target = mm
                    .target_type
                    .clone()
                    .and_then(|ty| self.bean(project, src, &ty));
                let sources: Vec<(String, Option<Rc<Bean>>, bool)> = mm
                    .sources
                    .iter()
                    .map(|p| {
                        (
                            p.name.clone(),
                            self.bean(project, src, &p.ty),
                            is_bean(&p.ty),
                        )
                    })
                    .collect();
                self.check_paths(project, &mm, target.as_ref(), &sources, &mut out);
                let Some(target) = target else { continue };
                // A `Map` source maps its keys, which nothing here can know.
                if policy == Policy::Ignore
                    || mm.opaque
                    || sources.iter().any(|(_, b, bean)| *bean && b.is_none())
                    || mm.sources.iter().any(|p| model::is_collection(&p.ty))
                {
                    continue;
                }
                let covered = |name: &str| {
                    mm.mappings.iter().any(|m| {
                        m.target
                            .as_ref()
                            .is_some_and(|t| t.text.split('.').next() == Some(name))
                    }) || sources.iter().any(|(param, bean, _)| {
                        param == name
                            || bean
                                .as_ref()
                                .is_some_and(|b| b.prop(name).is_some_and(|p| p.readable))
                    })
                };
                let unmapped: Vec<String> = target
                    .props
                    .iter()
                    .filter(|p| p.writable && !covered(&p.name))
                    .map(|p| p.name.clone())
                    .collect();
                if !unmapped.is_empty() {
                    let m = mm.method;
                    out.push(Finding::Unmapped {
                        name_start: m.name_start,
                        name_end: m.name_start + m.name.len(),
                        decl_start: m.decl_start,
                        props: unmapped,
                        policy,
                    });
                }
            }
        }
        out
    }

    /// Unknown names in `target = "a.b"` / `source = "p.a.b"`.
    fn check_paths(
        &mut self,
        project: &Project,
        mm: &MappingMethod,
        target: Option<&Rc<Bean>>,
        sources: &[(String, Option<Rc<Bean>>, bool)],
        out: &mut Vec<Finding>,
    ) {
        for m in &mm.mappings {
            if let (Some(t), Some(bean)) = (&m.target, target)
                && t.closed
                && t.text != "."
            {
                self.check_path(project, t, 0, bean.clone(), true, out);
            }
            let Some(s) = m.source.as_ref().filter(|s| s.closed && !s.text.is_empty()) else {
                continue;
            };
            let first = s.text.split('.').next().unwrap_or("");
            if let Some((_, bean, _)) = sources.iter().find(|(name, ..)| name == first) {
                // `param.a.b`
                if let Some(bean) = bean
                    && s.text.contains('.')
                {
                    self.check_path(project, s, first.len() + 1, bean.clone(), false, out);
                }
            } else if let [(_, Some(bean), _)] = sources {
                self.check_path(project, s, 0, bean.clone(), false, out);
            } else if sources.len() > 1 && sources.iter().all(|(_, b, is)| b.is_some() || !is) {
                let names: Vec<&str> = sources.iter().map(|(n, ..)| n.as_str()).collect();
                out.push(Finding::Unknown {
                    start: s.start,
                    end: s.start + first.len(),
                    message: format!(
                        "Paramètre source inconnu « {first} ». Avec plusieurs sources, le chemin commence par l'un de : {}.",
                        names.join(", ")
                    ),
                });
            }
        }
    }

    /// Walks the dotted path in `s` from byte `skip` of its text, starting at `bean`.
    fn check_path(
        &mut self,
        project: &Project,
        s: &StrValue,
        skip: usize,
        mut bean: Rc<Bean>,
        target: bool,
        out: &mut Vec<Finding>,
    ) {
        let mut at = skip;
        let segments: Vec<&str> = s.text[skip.min(s.text.len())..].split('.').collect();
        for (n, seg) in segments.iter().enumerate() {
            let last = n + 1 == segments.len();
            let Some(prop) = bean.prop(seg).filter(|p| {
                if target && last {
                    p.writable
                } else {
                    p.readable || p.writable
                }
            }) else {
                if !seg.is_empty() {
                    let kind = if target { "cible" } else { "source" };
                    out.push(Finding::Unknown {
                        start: s.start + at,
                        end: s.start + at + seg.len(),
                        message: format!("Propriété {kind} inconnue « {seg} » dans {}.", bean.name),
                    });
                }
                return;
            };
            if last {
                return;
            }
            let Some(next) = self.bean_of_prop(project, &prop.clone()) else {
                return;
            };
            bean = next;
            at += seg.len() + 1;
        }
    }

    /// The `target` / `source` string under the cursor and its method.
    fn string_at<'a>(
        &mut self,
        file: &'a JavaFile,
        cursor: usize,
    ) -> Option<(MappingMethod<'a>, StrValue, bool)> {
        for t in mapper_types(file) {
            for mm in mapping_methods(t) {
                for m in &mm.mappings {
                    for (sv, target) in [(&m.target, true), (&m.source, false)] {
                        if let Some(sv) = sv
                            && sv.start <= cursor
                            && cursor <= sv.end
                        {
                            let sv = sv.clone();
                            return Some((mm.clone(), sv, target));
                        }
                    }
                }
            }
        }
        None
    }

    /// The bean the path prefix `segments` leads to, and the source parameter
    /// named by its first segment, if any.
    fn walk(
        &mut self,
        project: &Project,
        src: &Source,
        mm: &MappingMethod,
        target: bool,
        segments: &[&str],
    ) -> Option<Rc<Bean>> {
        let (mut bean, rest) = if target {
            (
                self.bean(project, src, mm.target_type.as_deref()?)?,
                segments,
            )
        } else if let Some(p) = segments
            .first()
            .and_then(|f| mm.sources.iter().find(|p| p.name == *f))
        {
            (self.bean(project, src, &p.ty)?, &segments[1..])
        } else if let [single] = mm.sources.as_slice() {
            (self.bean(project, src, &single.ty)?, segments)
        } else {
            return None;
        };
        for seg in rest {
            let prop = bean.prop(seg)?.clone();
            bean = self.bean_of_prop(project, &prop)?;
        }
        Some(bean)
    }

    fn location(&mut self, project: &Project, prop: &Prop, target: bool) -> Option<Location> {
        let decl = prop.declaration(target)?;
        let src = self.source(project, &prop.path)?;
        Some(Location {
            path: prop.path.clone(),
            range: src.range(decl),
        })
    }
}

/// The document's text with a string being typed closed (`"…")`) at the
/// cursor, so it parses as a finished `@Mapping`.
fn closed_at(text: &str, cursor: usize) -> String {
    let line_start = text[..cursor].rfind('\n').map_or(0, |i| i + 1);
    let line_end = text[cursor..].find('\n').map_or(text.len(), |i| cursor + i);
    let before = &text[line_start..cursor];
    let quotes = before.matches('"').count() - before.matches("\\\"").count();
    if quotes.is_multiple_of(2) || text[cursor..line_end].contains('"') {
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

fn severity(p: Policy) -> Severity {
    if p == Policy::Error {
        Severity::Error
    } else {
        Severity::Warning
    }
}

fn quoted(props: &[String]) -> String {
    props.join(", ")
}

impl Providers for MapStruct {
    fn completion(
        &mut self,
        doc: &Document,
        at: Position,
        _trigger: Option<&str>,
    ) -> Vec<CompletionItem> {
        if doc.language != "java" || !doc.text.contains("@Mapping") {
            return Vec::new();
        }
        let Some(cursor) = offset(&doc.text, at) else {
            return Vec::new();
        };
        let Some(project) = host::project_of(&doc.path) else {
            return Vec::new();
        };
        let src = Source::new(&doc.path, closed_at(&doc.text, cursor));
        let Some((mm, sv, target)) = self.string_at(&src.file, cursor) else {
            return Vec::new();
        };
        let typed = &src.text[sv.start..cursor];
        let segments: Vec<&str> = typed.split('.').collect();
        let (prefix, last) = segments.split_at(segments.len() - 1);
        let Some(start) = at
            .character
            .checked_sub(last[0].encode_utf16().count() as u32)
        else {
            return Vec::new();
        };
        let replace = Range::new(Position::new(at.line, start), at);
        let mut items = Vec::new();
        // The first segment of a source path can name a parameter.
        if !target && prefix.is_empty() {
            for p in &mm.sources {
                items.push(CompletionItem {
                    replace: Some(replace),
                    detail: Some(p.ty.clone()),
                    sort_text: Some(format!("0{}", p.name)),
                    ..CompletionItem::new(&p.name, CompletionKind::Variable)
                });
            }
        }
        let mapped: Vec<String> = mm
            .mappings
            .iter()
            .filter_map(|m| m.target.as_ref())
            .filter(|t| t.start != sv.start)
            .map(|t| t.text.clone())
            .collect();
        if let Some(bean) = self.walk(&project, &src, &mm, target, prefix) {
            for p in &bean.props {
                let wanted = if target && prefix.is_empty() {
                    p.writable
                } else {
                    p.readable || p.writable
                };
                if !wanted {
                    continue;
                }
                let path = prefix
                    .iter()
                    .chain([&p.name.as_str()])
                    .copied()
                    .collect::<Vec<_>>()
                    .join(".");
                let done = target && mapped.contains(&path);
                items.push(CompletionItem {
                    replace: Some(replace),
                    detail: p.ty.clone(),
                    sort_text: Some(format!("{}{}", if done { 2 } else { 1 }, p.name)),
                    ..CompletionItem::new(&p.name, CompletionKind::Property)
                });
            }
        }
        items
    }

    fn definition(&mut self, doc: &Document, at: Position) -> Vec<Location> {
        if doc.language != "java" || !doc.text.contains("@Mapping") {
            return Vec::new();
        }
        let Some(cursor) = offset(&doc.text, at) else {
            return Vec::new();
        };
        let Some(project) = host::project_of(&doc.path) else {
            return Vec::new();
        };
        let src = Source::new(&doc.path, doc.text.clone());
        let Some((mm, sv, target)) = self.string_at(&src.file, cursor) else {
            return Vec::new();
        };
        // The segment under the cursor: `a.b|.c` → [a, b].
        let upto = sv.text[..cursor - sv.start].split('.').count();
        let segments: Vec<&str> = sv.text.split('.').take(upto).collect();
        let (prefix, last) = segments.split_at(segments.len() - 1);
        if !target
            && prefix.is_empty()
            && let Some(p) = mm.sources.iter().find(|p| p.name == last[0])
        {
            return vec![Location {
                path: doc.path.clone(),
                range: src.range((p.name_start, p.name_start + p.name.len())),
            }];
        }
        let Some(bean) = self.walk(&project, &src, &mm, target, prefix) else {
            return Vec::new();
        };
        let Some(prop) = bean.prop(last[0]).cloned() else {
            return Vec::new();
        };
        self.location(&project, &prop, target && prefix.is_empty())
            .into_iter()
            .collect()
    }

    fn code_actions(&mut self, doc: &Document, selection: Range) -> Vec<CodeAction> {
        if doc.language != "java" || !doc.text.contains("@Mapper") {
            return Vec::new();
        }
        let Some(project) = host::project_of(&doc.path) else {
            return Vec::new();
        };
        let src = Source::new(&doc.path, doc.text.clone());
        let mut actions = Vec::new();
        for f in self.analyze(&project, &src) {
            let Finding::Unmapped {
                name_start,
                decl_start,
                props,
                ..
            } = f
            else {
                continue;
            };
            let line = position(&src.text, name_start).line;
            if line < selection.start.line || line > selection.end.line {
                continue;
            }
            let decl = position(&src.text, decl_start);
            let line_start = src.text[..decl_start].rfind('\n').map_or(0, |i| i + 1);
            let indent: String = src.text[line_start..]
                .chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .collect();
            let lines: String = props
                .iter()
                .map(|p| format!("{indent}@Mapping(target = \"{p}\", ignore = true)\n"))
                .collect();
            let mut edits = vec![TextEdit {
                range: Range::new(Position::new(decl.line, 0), Position::new(decl.line, 0)),
                text: lines,
            }];
            if !src
                .file
                .imports
                .iter()
                .any(|i| i == "org.mapstruct.Mapping" || i == "org.mapstruct.*")
            {
                edits.push(import_edit(&src.text));
            }
            actions.push(CodeAction {
                title: format!(
                    "Ignorer les propriétés cible non mappées ({})",
                    quoted(&props)
                ),
                kind: Some("quickfix".into()),
                preferred: true,
                edits: vec![(doc.path.clone(), edits)],
                data: None,
            });
        }
        actions
    }
}

/// Adds `import org.mapstruct.Mapping;` after the last import (or the package).
fn import_edit(text: &str) -> TextEdit {
    let mut line = 0u32;
    for (n, l) in text.lines().enumerate() {
        let l = l.trim_start();
        if l.starts_with("import ") || l.starts_with("package ") {
            line = n as u32 + 1;
        }
    }
    TextEdit {
        range: Range::new(Position::new(line, 0), Position::new(line, 0)),
        text: "import org.mapstruct.Mapping;\n".into(),
    }
}

impl DiagnosticsProvider for MapStruct {
    fn diagnostics(&mut self, doc: &Document) -> Vec<Diagnostic> {
        if doc.language != "java" || !doc.text.contains("@Mapper") {
            return Vec::new();
        }
        let Some(project) = host::project_of(&doc.path) else {
            return Vec::new();
        };
        let src = Source::new(&doc.path, doc.text.clone());
        self.analyze(&project, &src)
            .into_iter()
            .map(|f| match f {
                Finding::Unmapped {
                    name_start,
                    name_end,
                    props,
                    policy,
                    ..
                } => {
                    let mut d = Diagnostic::new(
                        src.range((name_start, name_end)),
                        severity(policy),
                        format!("Propriétés cible non mappées : {}.", quoted(&props)),
                    );
                    d.code = Some("unmapped-target-properties".into());
                    d.source = Some(SOURCE.into());
                    d
                }
                Finding::Unknown {
                    start,
                    end,
                    message,
                } => {
                    let mut d = Diagnostic::new(src.range((start, end)), Severity::Error, message);
                    d.code = Some("unknown-property".into());
                    d.source = Some(SOURCE.into());
                    d
                }
            })
            .collect()
    }
}

impl Plugin for MapStruct {
    fn run_command(
        &mut self,
        id: &str,
        _ctx: &Invocation,
        _arg: Option<&str>,
    ) -> Result<Option<String>, Error> {
        Err(Error::NotFound(format!("command {id}")))
    }
}

register_plugin!(MapStruct, providers, diagnostics);

#[cfg(test)]
mod tests;
