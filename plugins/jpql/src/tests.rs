use super::*;
use openidea_plugin::mock::MockHost;
use openidea_plugin::{TextMatch, TextSearch};

const ABSTRACT: &str = "package fr.acme.bo;\n\n@MappedSuperclass\npublic abstract class AbstractEntity {\n    @Id\n    private Long id;\n}\n";
const CONTRAT: &str = r#"package fr.acme.bo;

import java.util.List;

@Entity
@Table(name = "CONTRAT")
public class Contrat extends AbstractEntity {
    private String statut;
    @ManyToOne
    private Client client;
    @OneToMany(mappedBy = "contrat")
    private List<Avenant> avenants;
    @Embedded
    private Periode periode;
}
"#;
const CLIENT: &str = "package fr.acme.bo;\n\n@Entity(name = \"Assure\")\npublic class Client extends AbstractEntity {\n    private String nom;\n}\n";
const AVENANT: &str = "package fr.acme.bo;\n\nimport java.time.LocalDate;\n\n@Entity\npublic class Avenant extends AbstractEntity {\n    private LocalDate dateEffet;\n    @ManyToOne private Contrat contrat;\n}\n";
const PERIODE: &str = "package fr.acme.bo;\n\n@Embeddable\npublic class Periode {\n    private LocalDate debut;\n    private LocalDate fin;\n}\n";

const REPO_PATH: &str = "/project/src/main/java/fr/acme/repository/ContratRepository.java";

fn repo(body: &str) -> String {
    format!(
        "package fr.acme.repository;\n\n\
         import fr.acme.bo.Contrat;\n\
         import org.springframework.data.jpa.repository.JpaRepository;\n\
         import org.springframework.data.jpa.repository.Query;\n\
         import org.springframework.data.repository.query.Param;\n\n\
         public interface ContratRepository extends JpaRepository<Contrat, Long> {{\n{body}}}\n"
    )
}

fn setup() -> MockHost {
    let host = MockHost::install();
    let files = [
        ("src/main/java/fr/acme/bo/AbstractEntity.java", ABSTRACT),
        ("src/main/java/fr/acme/bo/Contrat.java", CONTRAT),
        ("src/main/java/fr/acme/bo/Client.java", CLIENT),
        ("src/main/java/fr/acme/bo/Avenant.java", AVENANT),
        ("src/main/java/fr/acme/bo/Periode.java", PERIODE),
    ];
    for (p, t) in files {
        host.add_file(p, t);
    }
    let owned: Vec<(String, String)> = files
        .iter()
        .map(|(p, t)| (p.to_string(), t.to_string()))
        .collect();
    host.on_search(move |q, _| {
        let mut matches = Vec::new();
        for (path, text) in &owned {
            for (n, line) in text.lines().enumerate() {
                if let Some(col) = line.find(&q.pattern) {
                    let at = Position::new(n as u32, col as u32);
                    matches.push(TextMatch {
                        location: Location {
                            path: format!("/project/{path}"),
                            range: Range::new(at, at),
                        },
                        line: line.to_owned(),
                    });
                }
            }
        }
        Ok(TextSearch {
            matches,
            limit_hit: false,
        })
    });
    host
}

/// The plugin with its entity index built, as activation does.
fn plugin() -> Jpql {
    let mut p = Jpql::default();
    if let Some(project) = host::project_of(REPO_PATH) {
        p.build_index(&project);
    }
    p
}

fn doc(text: &str) -> Document {
    Document {
        path: REPO_PATH.into(),
        language: "java".into(),
        version: 1,
        text: text.into(),
    }
}

fn caret(text: &str) -> (String, Position) {
    let i = text.find('|').expect("a caret");
    let clean = format!("{}{}", &text[..i], &text[i + 1..]);
    (clean.clone(), position(&clean, i))
}

fn labels(items: &[CompletionItem]) -> Vec<String> {
    let mut v: Vec<_> = items.to_vec();
    v.sort_by(|a, b| a.sort_text.cmp(&b.sort_text));
    v.into_iter().map(|i| i.label).collect()
}

fn complete(body: &str) -> Vec<String> {
    let (text, at) = caret(&repo(body));
    labels(&plugin().completion(&doc(&text), at, None))
}

#[test]
fn completes_entities_attributes_and_parameters() {
    let _h = setup();
    assert_eq!(
        complete("    @Query(\"select c from |\")\n    List<Contrat> all();\n"),
        ["Assure", "Avenant", "Contrat"]
    );
    // Attributes, the mapped superclass's included.
    assert_eq!(
        complete("    @Query(\"select c from Contrat c where c.|\")\n    List<Contrat> all();\n"),
        ["avenants", "client", "id", "periode", "statut"]
    );
    // A path through a relation and an embeddable.
    assert_eq!(
        complete(
            "    @Query(\"select c from Contrat c where c.client.|\")\n    List<Contrat> f();\n"
        ),
        ["id", "nom"]
    );
    assert_eq!(
        complete(
            "    @Query(\"select c from Contrat c where c.periode.d|\")\n    List<Contrat> f();\n"
        ),
        ["debut", "fin"]
    );
    // A join alias over a collection.
    assert_eq!(
        complete(
            "    @Query(\"select c from Contrat c join c.avenants a where a.|\")\n    List<Contrat> f();\n"
        ),
        ["contrat", "dateEffet", "id"]
    );
    assert_eq!(
        complete(
            "    @Query(\"select c from Contrat c where c.statut = :|\")\n    List<Contrat> f(@Param(\"statut\") String s, Pageable p);\n"
        ),
        ["statut"]
    );
    assert_eq!(
        complete(
            "    @Query(\"select c from Contrat c join c.avenants a where |\")\n    List<Contrat> f();\n"
        ),
        ["a", "c"]
    );
}

#[test]
fn completes_in_concatenations_and_text_blocks() {
    let _h = setup();
    assert_eq!(
        complete(
            "    @Query(\"select c from Contrat c \" +\n           \"where c.cl|\")\n    List<Contrat> f();\n"
        ),
        ["avenants", "client", "id", "periode", "statut"]
    );
    assert_eq!(
        complete(
            "    @Query(\"\"\"\n        select c from Contrat c\n        where c.client.|\n        \"\"\")\n    List<Contrat> f();\n"
        ),
        ["id", "nom"]
    );
}

#[test]
fn completes_while_the_string_is_open() {
    let _h = setup();
    assert_eq!(
        complete("    @Query(\"select c from Contrat c where c.cli|\n    List<Contrat> f();\n")
            .len(),
        5
    );
}

#[test]
fn native_queries_are_left_alone() {
    let _h = setup();
    assert!(
        complete(
            "    @Query(value = \"select * from |\", nativeQuery = true)\n    List<Contrat> f();\n"
        )
        .is_empty()
    );
    let text = repo(
        "    @Query(value = \"select * from CONTRAT c where c.inconnu = :x\", nativeQuery = true)\n    List<Contrat> f();\n",
    );
    assert!(plugin().diagnostics(&doc(&text)).is_empty());
}

#[test]
fn reports_unknown_entities_attributes_and_parameters() {
    let _h = setup();
    let text = repo(
        "    @Query(\"select c from Contrat c join Clien x where c.client.nmo = :nom and c.statu = :statut\")\n\
         \x20   List<Contrat> f(@Param(\"statut\") String statut, @Param(\"oublie\") String o);\n",
    );
    let diags = plugin().diagnostics(&doc(&text));
    let msgs: Vec<_> = diags
        .iter()
        .map(|d| (d.severity, d.message.as_str()))
        .collect();
    assert!(
        msgs.contains(&(Severity::Error, "Entité JPA inconnue « Clien ».")),
        "{msgs:#?}"
    );
    assert!(
        msgs.contains(&(Severity::Error, "Attribut inconnu « nmo » dans Client.")),
        "{msgs:#?}"
    );
    assert!(
        msgs.contains(&(Severity::Error, "Attribut inconnu « statu » dans Contrat.")),
        "{msgs:#?}"
    );
    assert!(
        msgs.contains(&(
            Severity::Error,
            "Paramètre inconnu « :nom ». Paramètres de la méthode : statut, oublie."
        )),
        "{msgs:#?}"
    );
    assert!(
        msgs.contains(&(
            Severity::Warning,
            "@Param(\"oublie\") n'est pas utilisé dans la requête."
        )),
        "{msgs:#?}"
    );
    assert_eq!(diags.len(), 5, "{msgs:#?}");
    let bad = diags.iter().find(|d| d.message.contains("nmo")).unwrap();
    let line = text.lines().nth(bad.range.start.line as usize).unwrap();
    assert_eq!(
        &line[bad.range.start.character as usize..bad.range.end.character as usize],
        "nmo"
    );
}

#[test]
fn valid_queries_have_no_findings() {
    let _h = setup();
    let text = repo(
        "    @Query(\"select distinct c from Contrat c left join fetch c.avenants a join Assure cl on cl.id = c.client.id \" +\n\
         \x20          \"where c.periode.debut <= :date and a.contrat.statut = 'ACTIF' order by c.id\")\n\
         \x20   List<Contrat> f(@Param(\"date\") LocalDate date, Pageable page);\n\
         \x20   @Query(value = \"select c from Contrat c where c.statut = :statut\", countQuery = \"select count(c) from Contrat c\")\n\
         \x20   Page<Contrat> g(String statut, Pageable page);\n\
         \x20   @Query(\"select c from Contrat c where c.id = :#{#filtre.id}\")\n\
         \x20   List<Contrat> h(@Param(\"filtre\") Filtre filtre);\n",
    );
    let diags = plugin().diagnostics(&doc(&text));
    assert!(diags.is_empty(), "{diags:#?}");
}

#[test]
fn goes_to_entities_attributes_parameters_and_aliases() {
    let _h = setup();
    let go = |body: &str| {
        let (text, at) = caret(&repo(body));
        plugin().definition(&doc(&text), at)
    };
    let l = go("    @Query(\"select c from Con|trat c\")\n    List<Contrat> f();\n");
    assert_eq!(l[0].path, "/project/src/main/java/fr/acme/bo/Contrat.java");
    assert_eq!(l[0].range.start.line, 6);

    let l = go(
        "    @Query(\"select c from Contrat c where c.client.n|om = 'x'\")\n    List<Contrat> f();\n",
    );
    assert_eq!(l[0].path, "/project/src/main/java/fr/acme/bo/Client.java");
    assert_eq!(l[0].range.start.line, 4);

    let l = go("    @Query(\"select c from Contrat c where c.i|d = 1\")\n    List<Contrat> f();\n");
    assert_eq!(
        l[0].path,
        "/project/src/main/java/fr/acme/bo/AbstractEntity.java"
    );

    let (text, at) = caret(&repo(
        "    @Query(\"select c from Contrat c where c.statut = :sta|tut\")\n    List<Contrat> f(@Param(\"statut\") String s);\n",
    ));
    let l = plugin().definition(&doc(&text), at);
    assert_eq!(l[0].path, REPO_PATH);
    let line = text.lines().nth(l[0].range.start.line as usize).unwrap();
    assert_eq!(
        &line[l[0].range.start.character as usize..l[0].range.end.character as usize],
        "statut"
    );
    assert!(line.contains("@Param"));

    let (text, at) = caret(&repo(
        "    @Query(\"select c from Contrat c where |c.statut = 'A'\")\n    List<Contrat> f();\n",
    ));
    let l = plugin().definition(&doc(&text), at);
    let line = text.lines().nth(l[0].range.start.line as usize).unwrap();
    let s = l[0].range.start.character as usize;
    assert_eq!(&line[s - 8..s + 1], "Contrat c");
}

#[test]
fn a_superclass_from_a_jar_hides_no_attribute() {
    let h = setup();
    h.add_file(
        "src/main/java/fr/acme/bo/Agence.java",
        "package fr.acme.bo;\nimport org.springframework.data.jpa.domain.AbstractPersistable;\n@Entity\npublic class Agence extends AbstractPersistable<Long> {\n    private String code;\n}\n",
    );
    let text = "package fr.acme.repository;\nimport fr.acme.bo.Agence;\nimport org.springframework.data.jpa.repository.Query;\n\
                interface AgenceRepository {\n    @Query(\"select a from Agence a where a.id = 1 and a.code = 'X'\")\n    List<Agence> f();\n}\n";
    // Agence is not in the search mock: give the index a fresh entry.
    let mut p = Jpql {
        ..Default::default()
    };
    let mut idx = Index {
        complete: true,
        ..Index::default()
    };
    idx.entities.insert(
        "Agence".into(),
        vec!["/project/src/main/java/fr/acme/bo/Agence.java".into()],
    );
    p.index.insert("/project".into(), Rc::new(idx));
    assert!(p.diagnostics(&doc(text)).is_empty());
}

#[test]
fn named_queries_on_entities() {
    let _h = setup();
    let text = "package fr.acme.bo;\n@Entity\n@NamedQuery(name = \"Contrat.actifs\", query = \"select c from Contrat c where c.statu = 'A'\")\npublic class Contrat2 {}\n";
    let d = Document {
        path: "/project/src/main/java/fr/acme/bo/Contrat2.java".into(),
        language: "java".into(),
        version: 1,
        text: text.into(),
    };
    let diags = plugin().diagnostics(&d);
    assert_eq!(diags.len(), 1, "{diags:#?}");
    assert_eq!(diags[0].message, "Attribut inconnu « statu » dans Contrat.");
}

/// `EXAMPLES_DIR=… cargo test examples -- --ignored --nocapture`: runs the
/// checks over every file with a query in a real project and prints them.
#[test]
#[ignore]
fn examples() {
    let Ok(dir) = std::env::var("EXAMPLES_DIR") else {
        return;
    };
    let host = MockHost::install();
    let root = std::fs::canonicalize(&dir).unwrap().display().to_string();
    host.set_project_root(Some(&root));
    let mut all = Vec::new();
    let mut stack = vec![std::path::PathBuf::from(&root)];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "java") {
                let text = std::fs::read_to_string(&p).unwrap_or_default();
                let rel = p
                    .display()
                    .to_string()
                    .strip_prefix(&format!("{root}/"))
                    .unwrap()
                    .to_owned();
                host.add_file(&rel, &text);
                all.push((rel, text));
            }
        }
    }
    let files = all.clone();
    let root2 = root.clone();
    host.on_search(move |q, _| {
        let mut matches = Vec::new();
        for (path, text) in &files {
            for (n, line) in text.lines().enumerate() {
                if line.contains(&q.pattern) {
                    let at = Position::new(n as u32, 0);
                    matches.push(TextMatch {
                        location: Location {
                            path: format!("{root2}/{path}"),
                            range: Range::new(at, at),
                        },
                        line: line.to_owned(),
                    });
                }
            }
        }
        Ok(TextSearch {
            matches,
            limit_hit: false,
        })
    });
    let mut plugin = Jpql::default();
    if let Some(project) = host::projects().unwrap_or_default().first() {
        plugin.build_index(project);
    }
    let (mut files_with_queries, mut queries_seen) = (0, 0);
    for (rel, text) in all {
        if !(text.contains("@Query") || text.contains("NamedQuer")) {
            continue;
        }
        let src = Source::new(&format!("{root}/{rel}"), text.clone());
        let n = queries(&src).len();
        if n == 0 {
            continue;
        }
        files_with_queries += 1;
        queries_seen += n;
        let d = Document {
            path: format!("{root}/{rel}"),
            language: "java".into(),
            version: 1,
            text,
        };
        for diag in plugin.diagnostics(&d) {
            eprintln!("{rel}:{}: {}", diag.range.start.line + 1, diag.message);
        }
    }
    eprintln!("{files_with_queries} files, {queries_seen} queries");
}

#[test]
fn without_the_entity_list_editor_calls_still_work() {
    let _h = setup();
    // Before the background search ends: attributes still resolve, by file name.
    let (text, at) = caret(&repo(
        "    @Query(\"select c from Contrat c where c.client.|\")\n    List<Contrat> f();\n",
    ));
    let items = Jpql::default().completion(&doc(&text), at, None);
    assert_eq!(labels(&items), ["id", "nom"]);
    // And no « unknown entity » without the list.
    let text = repo("    @Query(\"select c from Inconnue c\")\n    List<Contrat> f();\n");
    assert!(Jpql::default().diagnostics(&doc(&text)).is_empty());
}
