use std::path::PathBuf;

fn generate(
    name: &str,
    schema: &str,
    configure: impl FnOnce(typed_cedar_build::Config) -> typed_cedar_build::Config,
) -> String {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let schema_path = dir.join("schema.cedarschema");
    std::fs::write(&schema_path, schema).unwrap();
    let out = dir.join("generated.rs");
    configure(typed_cedar_build::Config::new().schema("s", &schema_path))
        .out_file(&out)
        .generate()
        .unwrap();
    std::fs::read_to_string(out).unwrap()
}

#[test]
fn edge_cases() {
    let text = generate(
        "edge",
        r#"
        entity Root;
        action "root-action" appliesTo { principal: Root, resource: Root };
        namespace App {
            external entity Remote in [Root];
            entity Thing {
                type: String,
                "kebab-case": Long,
                kebabCase: Long,
                nested: { inner: Set<{ x: Long }> },
            };
            entity Mode enum ["type", "Type", "a b"];
            action "self" appliesTo { principal: Thing, resource: Thing };
        }
        "#,
        |c| c.entity_structs(true),
    );
    for needle in [
        "::typed_cedar::entity_type!(pub Root = \"Root\");",
        "pub external Remote = \"App::Remote\" in [super::Root]",
        "#[cedar(rename = \"type\")]\n        pub type_: ::std::string::String",
        "#[cedar(rename = \"kebab-case\")]",
        "pub kebab_case_: i64",
        "pub struct ThingNested",
        "pub struct ThingNestedInner",
        "#[cedar(rename = \"Type\")]\n        Type_,",
        "#[cedar(rename = \"a b\")]",
        "pub struct Self_;",
        "pub struct RootAction;",
        "id = \"root-action\",\n    namespace = \"\",",
        "macro_rules! __typed_cedar_ir_generated",
    ] {
        assert!(text.contains(needle), "missing {needle:?} in:\n{text}");
    }
}

#[test]
fn invalid_schema_is_reported() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("invalid");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("bad.cedarschema");
    std::fs::write(&path, "entity User { manager: Usr };").unwrap();
    let err = typed_cedar_build::Config::new()
        .schema("bad", &path)
        .out_file(dir.join("out.rs"))
        .generate()
        .unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains("bad.cedarschema is not a valid Cedar schema") && msg.contains("Usr"),
        "{msg}"
    );
}

#[test]
fn json_schemas() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("json");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("s.json");
    std::fs::write(&path, r#"{"NS": {"entityTypes": {"User": {"shape": {"type": "Record", "attributes": {"age": {"type": "Long"}}}}}, "actions": {}}}"#).unwrap();
    let out = dir.join("gen.rs");
    typed_cedar_build::Config::new()
        .schema("s", &path)
        .module_name("NS", "ns_mod")
        .out_file(&out)
        .generate()
        .unwrap();
    let text = std::fs::read_to_string(out).unwrap();
    assert!(text.contains("pub mod ns_mod"), "{text}");
    assert!(
        text.contains("entity_type!(pub User = \"NS::User\")"),
        "{text}"
    );
}

#[test]
fn check_ignores_formatting() {
    let schema = "namespace App { entity User { name: String, age: Long }; }";
    let text = generate("check", schema, |c| c);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("check");
    let out = dir.join("generated.rs");
    let check = || {
        typed_cedar_build::Config::new()
            .schema("s", dir.join("schema.cedarschema"))
            .out_file(&out)
            .check()
    };
    // Another formatting (one item per line, extra blank lines, a comment): still up to date.
    let reformatted = format!("// edited by hand\n\n{}", text.replace(";\n", ";\n\n"));
    std::fs::write(&out, &reformatted).unwrap();
    check().unwrap();
    // Changed code: stale, and the report shows the code change.
    std::fs::write(
        &out,
        reformatted.replace("\"App::User\"", "\"App::Person\""),
    )
    .unwrap();
    let err = check().unwrap_err().to_string();
    assert!(
        err.contains("out of date") && err.contains("App::Person"),
        "{err}"
    );
    assert!(!err.contains("edited by hand"), "{err}");
}
