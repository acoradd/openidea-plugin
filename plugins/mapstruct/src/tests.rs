use super::*;
use openidea_plugin::mock::MockHost;

const CAR: &str = r#"package com.acme.model;

import lombok.Data;

@Data
public class Car extends Vehicle {
    private String make;
    private int numberOfSeats;
    private Owner owner;
    private CarType type;
}
"#;

const VEHICLE: &str = r#"package com.acme.model;

public abstract class Vehicle {
    private Long id;
    public Long getId() { return id; }
    public void setId(Long id) { this.id = id; }
}
"#;

const OWNER: &str = r#"package com.acme.model;

public record Owner(String firstName, String lastName) {}
"#;

const CAR_DTO: &str = r#"package com.acme.dto;

import java.util.List;

public class CarDto {
    private Long id;
    private String make;
    private int seatCount;
    private String ownerName;
    private String color;
    private List<String> tags;

    public void setId(Long id) { this.id = id; }
    public void setMake(String make) { this.make = make; }
    public void setSeatCount(int seatCount) { this.seatCount = seatCount; }
    public void setOwnerName(String ownerName) { this.ownerName = ownerName; }
    public void setColor(String color) { this.color = color; }
    public List<String> getTags() { return tags; }
}
"#;

const MAPPER_PATH: &str = "/project/src/main/java/com/acme/mapper/CarMapper.java";

fn mapper(mappings: &str) -> String {
    format!(
        "package com.acme.mapper;\n\n\
         import com.acme.dto.CarDto;\n\
         import com.acme.model.*;\n\
         import org.mapstruct.Mapper;\n\
         import org.mapstruct.Mapping;\n\n\
         @Mapper(componentModel = \"spring\")\n\
         public interface CarMapper {{\n\
         {mappings}\
         \x20   CarDto toDto(Car car);\n\
         }}\n"
    )
}

fn setup() -> MockHost {
    let host = MockHost::install();
    host.add_file("src/main/java/com/acme/model/Car.java", CAR);
    host.add_file("src/main/java/com/acme/model/Vehicle.java", VEHICLE);
    host.add_file("src/main/java/com/acme/model/Owner.java", OWNER);
    host.add_file("src/main/java/com/acme/dto/CarDto.java", CAR_DTO);
    host
}

fn doc(text: &str) -> Document {
    Document {
        path: MAPPER_PATH.into(),
        language: "java".into(),
        version: 1,
        text: text.into(),
    }
}

/// The position just after the first `marker` in `text`, with the `|` removed.
fn caret(text: &str) -> (String, Position) {
    let i = text.find('|').expect("a caret");
    let clean = format!("{}{}", &text[..i], &text[i + 1..]);
    (clean.clone(), position(&clean, i))
}

fn labels(items: &[CompletionItem]) -> Vec<String> {
    let mut sorted = items.to_vec();
    sorted.sort_by(|a, b| a.sort_text.cmp(&b.sort_text));
    sorted.into_iter().map(|i| i.label).collect()
}

#[test]
fn reports_unmapped_target_properties() {
    let _host = setup();
    let text = mapper("    @Mapping(target = \"seatCount\", source = \"numberOfSeats\")\n");
    let diags = MapStruct::default().diagnostics(&doc(&text));
    assert_eq!(diags.len(), 1, "{diags:?}");
    let d = &diags[0];
    // id comes from Vehicle, make by name, tags is a getter-only collection.
    assert_eq!(
        d.message,
        "Propriétés cible non mappées : ownerName, color, tags."
    );
    assert_eq!(d.severity, Severity::Warning);
    let line = text.lines().position(|l| l.contains("toDto")).unwrap() as u32;
    assert_eq!(d.range.start.line, line);
    assert_eq!(
        &text.lines().nth(line as usize).unwrap()
            [d.range.start.character as usize..d.range.end.character as usize],
        "toDto"
    );
}

#[test]
fn ignored_and_nested_targets_count_as_mapped() {
    let _host = setup();
    let text = mapper(
        "    @Mapping(target = \"seatCount\", source = \"numberOfSeats\")\n\
         \x20   @Mapping(target = \"ownerName\", source = \"owner.lastName\")\n\
         \x20   @Mapping(target = \"color\", ignore = true)\n\
         \x20   @Mapping(target = \"tags\", ignore = true)\n",
    );
    assert_eq!(MapStruct::default().diagnostics(&doc(&text)), []);
}

#[test]
fn policies_from_the_mapper() {
    let _host = setup();
    let text = mapper("").replace(
        "componentModel = \"spring\"",
        "unmappedTargetPolicy = ReportingPolicy.IGNORE",
    );
    assert_eq!(MapStruct::default().diagnostics(&doc(&text)), []);
    let text = mapper("").replace(
        "componentModel = \"spring\"",
        "unmappedTargetPolicy = ReportingPolicy.ERROR",
    );
    assert_eq!(
        MapStruct::default().diagnostics(&doc(&text))[0].severity,
        Severity::Error
    );
}

#[test]
fn policy_from_a_mapper_config() {
    let host = setup();
    host.add_file(
        "src/main/java/com/acme/mapper/CentralConfig.java",
        "package com.acme.mapper;\n@MapperConfig(unmappedTargetPolicy = ReportingPolicy.IGNORE)\npublic interface CentralConfig {}\n",
    );
    let text = mapper("").replace(
        "componentModel = \"spring\"",
        "config = CentralConfig.class",
    );
    assert_eq!(MapStruct::default().diagnostics(&doc(&text)), []);
}

#[test]
fn unknown_properties_are_errors() {
    let _host = setup();
    let text = mapper(
        "    @Mapping(target = \"seatCont\", source = \"numberOfSeats\")\n\
         \x20   @Mapping(target = \"ownerName\", source = \"owner.lastNam\")\n",
    );
    let diags = MapStruct::default().diagnostics(&doc(&text));
    let messages: Vec<_> = diags.iter().map(|d| d.message.as_str()).collect();
    assert!(
        messages.contains(&"Propriété cible inconnue « seatCont » dans CarDto."),
        "{messages:?}"
    );
    assert!(
        messages.contains(&"Propriété source inconnue « lastNam » dans Owner."),
        "{messages:?}"
    );
    let bad = diags
        .iter()
        .find(|d| d.message.contains("lastNam"))
        .unwrap();
    let line = text.lines().nth(bad.range.start.line as usize).unwrap();
    assert_eq!(
        &line[bad.range.start.character as usize..bad.range.end.character as usize],
        "lastNam"
    );
}

#[test]
fn completes_target_properties() {
    let _host = setup();
    let (text, at) = caret(&mapper(
        "    @Mapping(target = \"seatCount\", source = \"numberOfSeats\")\n    @Mapping(target = \"o|\")\n",
    ));
    let items = MapStruct::default().completion(&doc(&text), at, None);
    // Writable properties only; seatCount (already mapped) sorts last.
    assert_eq!(
        labels(&items),
        ["color", "id", "make", "ownerName", "tags", "seatCount"]
    );
    let replace = items[0].replace.unwrap();
    assert_eq!(replace.end, at);
    assert_eq!(replace.start.character, at.character - 1);
}

#[test]
fn completes_source_properties_and_nested_paths() {
    let _host = setup();
    let (text, at) = caret(&mapper(
        "    @Mapping(target = \"ownerName\", source = \"|\")\n",
    ));
    let items = MapStruct::default().completion(&doc(&text), at, None);
    assert_eq!(
        labels(&items),
        ["car", "id", "make", "numberOfSeats", "owner", "type"]
    );

    let (text, at) = caret(&mapper(
        "    @Mapping(target = \"ownerName\", source = \"owner.|\")\n",
    ));
    let items = MapStruct::default().completion(&doc(&text), at, None);
    assert_eq!(labels(&items), ["firstName", "lastName"]);
    assert_eq!(items[0].replace.unwrap(), Range::new(at, at));

    let (text, at) = caret(&mapper(
        "    @Mapping(target = \"ownerName\", source = \"car.owner.f|\")\n",
    ));
    let items = MapStruct::default().completion(&doc(&text), at, None);
    assert_eq!(labels(&items), ["firstName", "lastName"]);
}

#[test]
fn completes_while_the_string_is_still_open() {
    let _host = setup();
    let (text, at) = caret(&mapper("    @Mapping(target = \"col|\n"));
    let items = MapStruct::default().completion(&doc(&text), at, None);
    assert!(labels(&items).contains(&"color".to_owned()), "{items:?}");
}

#[test]
fn goes_to_the_property() {
    let _host = setup();
    let (text, at) = caret(&mapper(
        "    @Mapping(target = \"seat|Count\", source = \"owner.lastName\")\n",
    ));
    let locs = MapStruct::default().definition(&doc(&text), at);
    assert_eq!(locs.len(), 1);
    assert_eq!(
        locs[0].path,
        "/project/src/main/java/com/acme/dto/CarDto.java"
    );
    let line = CAR_DTO
        .lines()
        .nth(locs[0].range.start.line as usize)
        .unwrap();
    assert!(line.contains("setSeatCount"), "{line}");

    let (text, at) = caret(&mapper(
        "    @Mapping(target = \"ownerName\", source = \"owner.last|Name\")\n",
    ));
    let locs = MapStruct::default().definition(&doc(&text), at);
    assert_eq!(
        locs[0].path,
        "/project/src/main/java/com/acme/model/Owner.java"
    );
    assert_eq!(locs[0].range.start.line, 2);

    // An inherited property lands in the superclass.
    let (text, at) = caret(&mapper("    @Mapping(target = \"id\", source = \"i|d\")\n"));
    let locs = MapStruct::default().definition(&doc(&text), at);
    assert_eq!(
        locs[0].path,
        "/project/src/main/java/com/acme/model/Vehicle.java"
    );

    // The first segment of a source can be the parameter.
    let (text, at) = caret(&mapper(
        "    @Mapping(target = \"make\", source = \"c|ar.make\")\n",
    ));
    let locs = MapStruct::default().definition(&doc(&text), at);
    assert_eq!(locs[0].path, MAPPER_PATH);
}

#[test]
fn quick_fix_ignores_the_unmapped_properties() {
    let _host = setup();
    let text = mapper("    @Mapping(target = \"seatCount\", source = \"numberOfSeats\")\n")
        .replace("import org.mapstruct.Mapping;\n", "");
    let line = text.lines().position(|l| l.contains("toDto")).unwrap() as u32;
    let actions = MapStruct::default().code_actions(
        &doc(&text),
        Range::new(Position::new(line, 4), Position::new(line, 4)),
    );
    assert_eq!(actions.len(), 1);
    let (path, edits) = &actions[0].edits[0];
    assert_eq!(path, MAPPER_PATH);
    assert!(
        edits[0]
            .text
            .contains("    @Mapping(target = \"ownerName\", ignore = true)\n")
    );
    assert!(
        edits[0]
            .text
            .contains("@Mapping(target = \"tags\", ignore = true)")
    );
    assert_eq!(edits[1].text, "import org.mapstruct.Mapping;\n");
    // Inserted above the method's annotations.
    let first_ann = text
        .lines()
        .position(|l| l.contains("@Mapping(target = \"seatCount\""))
        .unwrap() as u32;
    assert_eq!(edits[0].range.start.line, first_ann);
}

#[test]
fn multiple_sources_and_update_methods() {
    let _host = setup();
    let text = "package com.acme.mapper;\n\nimport com.acme.dto.CarDto;\nimport com.acme.model.*;\n\n\
                @Mapper\npublic abstract class CarMapper {\n\
                \x20   @Mapping(target = \"seatCount\", source = \"car.numberOfSeats\")\n\
                \x20   @Mapping(target = \"ownerName\", source = \"owner.lastName\")\n\
                \x20   @Mapping(target = \"tags\", ignore = true)\n\
                \x20   public abstract void update(Car car, Owner owner, String color, @MappingTarget CarDto dto);\n\
                \x20   protected String helper(String s) { return s; }\n}\n";
    // color comes from the parameter named like it.
    assert_eq!(MapStruct::default().diagnostics(&doc(text)), []);
    let bad = text.replace("owner.lastName", "lastName");
    let diags = MapStruct::default().diagnostics(&doc(&bad));
    assert_eq!(diags.len(), 1, "{diags:?}");
    assert!(
        diags[0]
            .message
            .starts_with("Paramètre source inconnu « lastName »"),
        "{}",
        diags[0].message
    );
}

#[test]
fn types_outside_the_project_are_not_guessed() {
    let _host = setup();
    let text = mapper("").replace("CarDto toDto(Car car)", "ExternalDto toDto(Car car)");
    assert_eq!(MapStruct::default().diagnostics(&doc(&text)), []);
}

#[test]
fn nested_mappers_and_member_types() {
    let host = setup();
    host.add_file(
        "src/main/java/com/acme/dto/Outer.java",
        "package com.acme.dto;\npublic class Outer {\n    public static class Inner {\n        private String code;\n        public void setCode(String c) {}\n    }\n}\n",
    );
    let text = "package com.acme.mapper;\n\nimport com.acme.dto.Outer;\nimport com.acme.model.*;\n\n\
                public class Holder {\n    @Mapper\n    public interface M {\n\
                \x20       Outer.Inner map(Car car);\n    }\n}\n";
    let diags = MapStruct::default().diagnostics(&doc(text));
    assert_eq!(diags.len(), 1, "{diags:?}");
    assert_eq!(diags[0].message, "Propriétés cible non mappées : code.");
}

/// `EXAMPLES_DIR=… cargo test examples -- --ignored --nocapture`: runs the
/// diagnostics over every mapper of a real project and prints them.
#[test]
#[ignore]
fn examples() {
    let Ok(dir) = std::env::var("EXAMPLES_DIR") else {
        return;
    };
    let host = MockHost::install();
    let root = std::fs::canonicalize(&dir).unwrap().display().to_string();
    host.set_project_root(Some(&root));
    let mut stack = vec![std::path::PathBuf::from(&root)];
    let mut mappers = Vec::new();
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "java") {
                let text = std::fs::read_to_string(&p).unwrap_or_default();
                let path = p.display().to_string();
                host.add_file(path.strip_prefix(&format!("{root}/")).unwrap(), &text);
                if text.contains("@Mapper") {
                    mappers.push((path, text));
                }
            }
        }
    }
    let mut plugin = MapStruct::default();
    for (path, text) in mappers {
        let d = Document {
            path: path.clone(),
            language: "java".into(),
            version: 1,
            text,
        };
        for diag in plugin.diagnostics(&d) {
            eprintln!(
                "{}:{}: {}",
                path.strip_prefix(&root).unwrap(),
                diag.range.start.line + 1,
                diag.message
            );
        }
    }
}
