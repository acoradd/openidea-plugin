//! JPA persistent types as JPQL sees them: entity names and attributes.

use crate::java::{self, Annotation, TypeDecl, Value, has};

/// A persistent attribute and where it is declared (byte range in `path`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attr {
    pub name: String,
    /// Its type as written; for a collection, its element (a map: its value).
    pub ty: String,
    pub collection: bool,
    pub path: String,
    pub range: (usize, usize),
}

/// Whether a type is persistent: an entity, an embeddable or a mapped superclass.
pub fn is_persistent(t: &TypeDecl) -> bool {
    ["Entity", "Embeddable", "MappedSuperclass"]
        .iter()
        .any(|a| has(&t.annotations, a))
}

/// The name JPQL uses for an entity: `@Entity(name = "…")`, else the class name.
pub fn entity_name(t: &TypeDecl) -> Option<String> {
    let a: &Annotation = t.annotations.iter().find(|a| a.name == "Entity")?;
    match a.arg("name") {
        Some(Value::Str(s)) if !s.text.is_empty() => Some(s.text.clone()),
        _ => Some(t.name.clone()),
    }
}

const COLLECTIONS: [&str; 13] = [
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
    "SortedMap",
];

/// Top-level type arguments: `Map<String, List<X>>` → [`String`, `List<X>`].
fn type_args(ty: &str) -> Vec<&str> {
    let (Some(open), Some(close)) = (ty.find('<'), ty.rfind('>')) else {
        return Vec::new();
    };
    if close <= open {
        return Vec::new();
    }
    let inner = &ty[open + 1..close];
    let (mut out, mut depth, mut start) = (Vec::new(), 0usize, 0usize);
    for (i, c) in inner.char_indices() {
        match c {
            '<' => depth += 1,
            '>' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                out.push(inner[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(inner[start..].trim());
    out
}

/// (element type, is a collection) for an attribute's declared type.
fn element(ty: &str) -> (String, bool) {
    let raw = java::raw_name(ty);
    if ty.ends_with("[]") && raw != "byte" && raw != "Byte" && raw != "char" && raw != "Character" {
        return (ty.trim_end_matches("[]").to_owned(), true);
    }
    if COLLECTIONS.contains(&raw) {
        let args = type_args(ty);
        let elem = if raw.contains("Map") {
            args.get(1)
        } else {
            args.first()
        };
        return (
            elem.map_or_else(String::new, |e| {
                e.trim_start_matches("? extends ").to_owned()
            }),
            true,
        );
    }
    (ty.to_owned(), false)
}

/// The attributes a persistent type declares itself (field access, or
/// property access when it has getters and no mapped fields).
pub fn own_attrs(t: &TypeDecl, path: &str) -> Vec<Attr> {
    let mut out = Vec::new();
    let skip = |anns: &[Annotation]| has(anns, "Transient");
    for f in t
        .fields
        .iter()
        .filter(|f| !f.is("static") && !f.is("transient") && !skip(&f.annotations))
    {
        let (ty, collection) = element(&f.ty);
        out.push(Attr {
            name: f.name.clone(),
            ty,
            collection,
            path: path.to_owned(),
            range: (f.name_start, f.name_start + f.name.len()),
        });
    }
    if out.is_empty() {
        for m in &t.methods {
            let Some(ret) = &m.ret else { continue };
            if m.is("static") || !m.params.is_empty() || ret == "void" || skip(&m.annotations) {
                continue;
            }
            let bare = m
                .name
                .strip_prefix("get")
                .or_else(|| m.name.strip_prefix("is"));
            let Some(bare) = bare.filter(|b| b.starts_with(char::is_uppercase)) else {
                continue;
            };
            let mut chars = bare.chars();
            let first = chars.next().unwrap_or_default();
            let name: String = first.to_lowercase().chain(chars).collect();
            let (ty, collection) = element(ret);
            out.push(Attr {
                name,
                ty,
                collection,
                path: path.to_owned(),
                range: (m.name_start, m.name_start + m.name.len()),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::parse;

    #[test]
    fn entities_and_attributes() {
        let src = r#"@Entity(name = "Contrat")
@Table(name = "CONTRAT")
public class ContratGestion extends AbstractEntity {
    private static final long serialVersionUID = 1L;
    @Id private Long id;
    @ManyToOne private Client client;
    @OneToMany(mappedBy = "contrat") private List<Avenant> avenants;
    private Map<String, Garantie> garanties;
    @Transient private String libelle;
    private transient int cache;
    @Embedded private Periode periode;
}"#;
        let t = &parse(src).types[0];
        assert!(is_persistent(t));
        assert_eq!(entity_name(t).as_deref(), Some("Contrat"));
        let attrs = own_attrs(t, "/p/C.java");
        let names: Vec<_> = attrs
            .iter()
            .map(|a| (a.name.as_str(), a.ty.as_str(), a.collection))
            .collect();
        assert_eq!(
            names,
            [
                ("id", "Long", false),
                ("client", "Client", false),
                ("avenants", "Avenant", true),
                ("garanties", "Garantie", true),
                ("periode", "Periode", false)
            ]
        );
        let plain = &parse("@Entity public class Client { private String nom; }").types[0];
        assert_eq!(entity_name(plain).as_deref(), Some("Client"));
    }

    #[test]
    fn property_access() {
        let t = &parse("@Entity class A { @Id public Long getId() { return 1L; } public boolean isActif() { return true; } }")
            .types[0];
        let names: Vec<_> = own_attrs(t, "").into_iter().map(|a| a.name).collect();
        assert_eq!(names, ["id", "actif"]);
    }
}
