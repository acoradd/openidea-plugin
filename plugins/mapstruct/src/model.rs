//! What MapStruct sees in parsed Java: bean properties and mapping methods.

use crate::java::{self, Annotation, JavaFile, Method, Param, StrValue, TypeDecl, Value, has};

/// A bean property and where it is declared (byte ranges in `path`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Prop {
    pub name: String,
    /// Its type as written (in the declaring file).
    pub ty: Option<String>,
    pub readable: bool,
    pub writable: bool,
    pub path: String,
    pub getter: Option<(usize, usize)>,
    pub setter: Option<(usize, usize)>,
    pub field: Option<(usize, usize)>,
    pub param: Option<(usize, usize)>,
}

impl Prop {
    /// Where Go to Definition lands: for a target the setter, for a source the getter.
    pub fn declaration(&self, target: bool) -> Option<(usize, usize)> {
        let order = if target {
            [self.setter, self.field, self.param, self.getter]
        } else {
            [self.getter, self.field, self.param, self.setter]
        };
        order.into_iter().flatten().next()
    }
}

/// `java.beans.Introspector.decapitalize`.
pub fn decapitalize(name: &str) -> String {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    if chars.next().is_some_and(char::is_uppercase) && first.is_uppercase() {
        return name.to_owned();
    }
    first
        .to_lowercase()
        .chain(name[first.len_utf8()..].chars())
        .collect()
}

const COLLECTIONS: [&str; 12] = [
    "List",
    "ArrayList",
    "LinkedList",
    "Set",
    "HashSet",
    "LinkedHashSet",
    "TreeSet",
    "SortedSet",
    "Collection",
    "Map",
    "HashMap",
    "LinkedHashMap",
];

pub fn is_collection(ty: &str) -> bool {
    COLLECTIONS.contains(&java::raw_name(ty)) || ty.ends_with("[]")
}

const VALUE_TYPES: [&str; 40] = [
    "void",
    "boolean",
    "byte",
    "short",
    "int",
    "long",
    "char",
    "float",
    "double",
    "Boolean",
    "Byte",
    "Short",
    "Integer",
    "Long",
    "Character",
    "Float",
    "Double",
    "Number",
    "String",
    "CharSequence",
    "Object",
    "BigDecimal",
    "BigInteger",
    "Date",
    "Calendar",
    "Instant",
    "LocalDate",
    "LocalDateTime",
    "LocalTime",
    "OffsetDateTime",
    "ZonedDateTime",
    "Duration",
    "Period",
    "UUID",
    "Optional",
    "Stream",
    "Iterable",
    "Class",
    "Enum",
    "Timestamp",
];

/// Whether a type can be a bean whose properties MapStruct maps.
pub fn is_bean(ty: &str) -> bool {
    let raw = java::raw_name(ty);
    !ty.is_empty()
        && !VALUE_TYPES.contains(&raw)
        && !is_collection(ty)
        && raw.chars().next().is_some_and(char::is_uppercase)
}

pub fn merge(props: &mut Vec<Prop>, p: Prop) {
    if let Some(e) = props.iter_mut().find(|e| e.name == p.name) {
        e.readable |= p.readable;
        e.writable |= p.writable;
        e.ty = e.ty.take().or(p.ty);
        e.getter = e.getter.or(p.getter);
        e.setter = e.setter.or(p.setter);
        e.field = e.field.or(p.field);
        e.param = e.param.or(p.param);
    } else {
        props.push(p);
    }
}

/// The properties a type declares itself (not its supertypes'), as MapStruct
/// reads them: getters, setters, public fields, record components,
/// constructor parameters, and what Lombok generates.
pub fn own_props(t: &TypeDecl, path: &str) -> Vec<Prop> {
    let mut props: Vec<Prop> = Vec::new();
    let new = |name: &str| Prop {
        name: name.to_owned(),
        path: path.to_owned(),
        ..Prop::default()
    };
    let range = |start: usize, name: &str| Some((start, start + name.len()));
    if t.kind == "enum" || t.kind == "@interface" {
        return props;
    }
    let anns = &t.annotations;
    let data = has(anns, "Data");
    let value = has(anns, "Value");
    let getters = data || value || has(anns, "Getter");
    let setters = data || has(anns, "Setter");
    let ctor = value
        || has(anns, "Builder")
        || has(anns, "SuperBuilder")
        || has(anns, "AllArgsConstructor")
        || (data && t.fields.iter().any(|f| f.is("final") && !f.is("static")));

    for c in &t.components {
        merge(
            &mut props,
            Prop {
                ty: Some(c.ty.clone()),
                readable: true,
                writable: true,
                getter: range(c.name_start, &c.name),
                param: range(c.name_start, &c.name),
                ..new(&c.name)
            },
        );
    }
    for f in t.fields.iter().filter(|f| !f.is("static")) {
        let public = f.is("public") || t.kind == "record";
        let readable = public || getters || has(&f.annotations, "Getter");
        let writable = (public && !f.is("final"))
            || ((setters || has(&f.annotations, "Setter")) && !f.is("final"))
            || ctor
            || (data && f.is("final"));
        merge(
            &mut props,
            Prop {
                ty: Some(f.ty.clone()),
                readable,
                writable,
                field: range(f.name_start, &f.name),
                ..new(&f.name)
            },
        );
    }
    let mut any_setter = false;
    for m in t
        .methods
        .iter()
        .filter(|m| !m.is("static") && !m.is("private"))
    {
        let Some(ret) = &m.ret else { continue };
        let at = range(m.name_start, &m.name);
        if m.params.is_empty() && ret != "void" {
            let bare = m.name.strip_prefix("get").or_else(|| {
                m.name
                    .strip_prefix("is")
                    .filter(|_| ret == "boolean" || ret == "Boolean")
            });
            // Like MapStruct, any name longer than the prefix is an accessor:
            // `getpName()` reads `pName`.
            if let Some(bare) = bare.filter(|b| !b.is_empty()) {
                let name = decapitalize(bare);
                if name != "class" {
                    merge(
                        &mut props,
                        Prop {
                            ty: Some(ret.clone()),
                            readable: true,
                            getter: at,
                            ..new(&name)
                        },
                    );
                }
            }
        } else if m.params.len() == 1
            && let Some(bare) = m
                .name
                .strip_prefix("set")
                // `setpName(..)` writes `pName`, but MapStruct reads a fluent
                // `settlementDate(..)` as `settlementDate`, not `tlementDate`.
                .filter(|b| {
                    !b.is_empty()
                        && (ret == "void" || b.chars().next().is_some_and(|c| !c.is_lowercase()))
                })
        {
            any_setter = true;
            merge(
                &mut props,
                Prop {
                    ty: Some(m.params[0].ty.clone()),
                    writable: true,
                    setter: at,
                    ..new(&decapitalize(bare))
                },
            );
        }
    }
    // An immutable type: MapStruct uses its constructor's parameters.
    if !any_setter && !ctor && t.kind == "class" {
        let ctors: Vec<&Method> = t
            .methods
            .iter()
            .filter(|m| m.ret.is_none() && !m.is("private") && !m.params.is_empty())
            .collect();
        let chosen = ctors
            .iter()
            .find(|m| has(&m.annotations, "Default"))
            .or(ctors.iter().max_by_key(|m| m.params.len()));
        if let Some(c) = chosen {
            for p in &c.params {
                merge(
                    &mut props,
                    Prop {
                        ty: Some(p.ty.clone()),
                        writable: true,
                        param: range(p.name_start, &p.name),
                        ..new(&p.name)
                    },
                );
            }
        }
    }
    // A collection with only a getter is still a target (MapStruct adds to it).
    for p in props.iter_mut() {
        if !p.writable && p.getter.is_some() && p.ty.as_deref().is_some_and(is_collection) {
            p.writable = true;
        }
    }
    props
}

/// How unmapped target properties are reported.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Policy {
    Ignore,
    Warn,
    Error,
}

/// `unmappedTargetPolicy` of a `@Mapper` / `@MapperConfig`, if it sets one.
pub fn policy_of(a: &Annotation) -> Option<Policy> {
    match a.arg("unmappedTargetPolicy") {
        Some(Value::Other(v)) if v.ends_with("IGNORE") => Some(Policy::Ignore),
        Some(Value::Other(v)) if v.ends_with("ERROR") => Some(Policy::Error),
        Some(Value::Other(v)) if v.ends_with("WARN") => Some(Policy::Warn),
        _ => None,
    }
}

/// `config = Foo.class` of a `@Mapper`.
pub fn config_of(a: &Annotation) -> Option<String> {
    match a.arg("config") {
        Some(Value::Other(v)) => v.strip_suffix(".class").map(str::to_owned),
        _ => None,
    }
}

/// One `@Mapping`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MappingRef {
    pub target: Option<StrValue>,
    pub source: Option<StrValue>,
    pub ignore: bool,
}

fn collect(v: &Value, out: &mut Vec<MappingRef>) {
    match v {
        Value::Annotation(a) if a.name == "Mapping" => out.push(mapping(a)),
        Value::Array(items) => items.iter().for_each(|i| collect(i, out)),
        _ => {}
    }
}

fn str_arg(a: &Annotation, key: &str) -> Option<StrValue> {
    match a.arg(key) {
        Some(Value::Str(s)) => Some(s.clone()),
        _ => None,
    }
}

fn mapping(a: &Annotation) -> MappingRef {
    MappingRef {
        target: str_arg(a, "target"),
        source: str_arg(a, "source"),
        ignore: a.is_true("ignore"),
    }
}

/// A method of a `@Mapper` type and what MapStruct maps in it.
#[derive(Clone, Debug)]
pub struct MappingMethod<'a> {
    pub method: &'a Method,
    pub mappings: Vec<MappingRef>,
    /// The `@MappingTarget` parameter's type, else the return type.
    pub target_type: Option<String>,
    /// Source parameters (`@MappingTarget`, `@Context` and `@TargetType` left out).
    pub sources: Vec<&'a Param>,
    /// MapStruct generates it (abstract, no body).
    pub generated: bool,
    /// `@BeanMapping(ignoreByDefault = true)`, `@InheritConfiguration`… or a
    /// `target = "."`: what is mapped is not all in sight.
    pub opaque: bool,
}

pub fn mapper_types(f: &JavaFile) -> impl Iterator<Item = &TypeDecl> {
    java::all_types(&f.types)
        .into_iter()
        .filter(|t| has(&t.annotations, "Mapper"))
}

pub fn mapping_methods(t: &TypeDecl) -> Vec<MappingMethod<'_>> {
    let interface = t.kind == "interface";
    t.methods
        .iter()
        .filter(|m| m.ret.is_some() && !m.is("static") && !m.is("private"))
        .map(|m| {
            let mut mappings = Vec::new();
            let mut opaque = false;
            for a in &m.annotations {
                match a.name.as_str() {
                    "Mapping" => mappings.push(mapping(a)),
                    "Mappings" => {
                        if let Some(v) = a.arg("value") {
                            collect(v, &mut mappings);
                        }
                    }
                    "BeanMapping" => opaque |= a.is_true("ignoreByDefault"),
                    "InheritConfiguration" | "InheritInverseConfiguration" => opaque = true,
                    _ => {}
                }
            }
            opaque |= mappings
                .iter()
                .any(|m| m.target.as_ref().is_some_and(|t| t.text == "."));
            let target_param = m
                .params
                .iter()
                .find(|p| has(&p.annotations, "MappingTarget"));
            let target_type = target_param
                .map(|p| p.ty.clone())
                .or_else(|| m.ret.clone().filter(|r| r != "void"));
            let sources = m
                .params
                .iter()
                .filter(|p| {
                    !["MappingTarget", "Context", "TargetType"]
                        .iter()
                        .any(|a| has(&p.annotations, a))
                })
                .collect();
            let generated = if interface {
                !m.has_body && !m.is("default")
            } else {
                m.is("abstract")
            };
            MappingMethod {
                method: m,
                mappings,
                target_type,
                sources,
                generated,
                opaque,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::parse;

    fn names(props: &[Prop], f: impl Fn(&Prop) -> bool) -> Vec<String> {
        let mut v: Vec<_> = props
            .iter()
            .filter(|p| f(p))
            .map(|p| p.name.clone())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn bean_properties() {
        let src = "class Car { private String make; private int seats; private List<String> tags;\n\
                   public String getMake() { return make; } public void setMake(String m) {}\n\
                   public int getSeats() { return seats; }\n\
                   public boolean isNew() { return true; } public List<String> getTags() { return tags; }\n\
                   public String getURL() { return null; } public static Car of() { return null; } }";
        let t = &parse(src).types[0];
        let props = own_props(t, "/p/Car.java");
        assert_eq!(
            names(&props, |p| p.readable),
            ["URL", "make", "new", "seats", "tags"]
        );
        assert_eq!(names(&props, |p| p.writable), ["make", "tags"]);
        let make = props.iter().find(|p| p.name == "make").unwrap();
        assert_eq!(
            &src[make.setter.unwrap().0..make.setter.unwrap().1],
            "setMake"
        );
        assert_eq!(
            &src[make.declaration(false).unwrap().0..make.declaration(false).unwrap().1],
            "getMake"
        );

        // Accessors with a lowercase letter after the prefix, as some IDEs
        // generate them for `pName`; a fluent `settle..` keeps its whole name.
        let src = "class P { private String pName;\n\
                   public String getpName() { return pName; } public void setpName(String p) {}\n\
                   public P settlementDate(String d) { return this; } }";
        let props = own_props(&parse(src).types[0], "/p/P.java");
        assert_eq!(names(&props, |p| p.readable), ["pName"]);
        assert_eq!(names(&props, |p| p.writable), ["pName"]);
        let p_name = props.iter().find(|p| p.name == "pName").unwrap();
        assert_eq!(
            &src[p_name.setter.unwrap().0..p_name.setter.unwrap().1],
            "setpName"
        );
    }

    #[test]
    fn lombok_records_and_constructors() {
        let data = &parse("@Data class A { private String a; private static int X; }").types[0];
        assert_eq!(
            names(&own_props(data, ""), |p| p.readable && p.writable),
            ["a"]
        );
        let value = &parse("@Value class A { String a; }").types[0];
        assert_eq!(
            names(&own_props(value, ""), |p| p.readable && p.writable),
            ["a"]
        );
        let rec = &parse("record R(String a, int b) {}").types[0];
        assert_eq!(
            names(&own_props(rec, ""), |p| p.readable && p.writable),
            ["a", "b"]
        );
        let immutable = &parse(
            "class I { private final String a; public I(String a) { this.a = a; } public String getA() { return a; } }",
        )
        .types[0];
        assert_eq!(names(&own_props(immutable, ""), |p| p.writable), ["a"]);
    }

    #[test]
    fn mapping_methods_of_a_mapper() {
        let src = r#"@Mapper(unmappedTargetPolicy = ReportingPolicy.ERROR, config = Cfg.class)
public abstract class M {
    @Mappings({@Mapping(target = "a", source = "b"), @Mapping(target = "c", ignore = true)})
    public abstract Dto map(Entity e, @Context Locale l);
    @InheritConfiguration
    public abstract void update(Entity e, @MappingTarget Dto d);
    protected String helper(String s) { return s; }
}"#;
        let f = parse(src);
        let t = mapper_types(&f).next().unwrap();
        assert_eq!(policy_of(&t.annotations[0]), Some(Policy::Error));
        assert_eq!(config_of(&t.annotations[0]).as_deref(), Some("Cfg"));
        let ms = mapping_methods(t);
        assert_eq!(ms.len(), 3);
        assert_eq!(ms[0].mappings.len(), 2);
        assert_eq!(ms[0].mappings[0].target.as_ref().unwrap().text, "a");
        assert_eq!(ms[0].mappings[0].source.as_ref().unwrap().text, "b");
        assert!(ms[0].mappings[1].ignore);
        assert_eq!(
            ms[0]
                .sources
                .iter()
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>(),
            ["e"]
        );
        assert!(ms[0].generated && !ms[0].opaque);
        assert_eq!(ms[1].target_type.as_deref(), Some("Dto"));
        assert!(ms[1].opaque);
        assert!(!ms[2].generated);
    }
}
