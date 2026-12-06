//! The IR's Cedar-syntax printer round-trips through Cedar's parser.

use typed_cedar::__private::ir;

const SCHEMA: &str = r#"
type Shared = { "a b": Long, "q\"uote"?: String };

entity Root;

namespace App {
    @doc("Info.\nSecond \"line\".")
    type Info = {
        @doc("The address.")
        ip: ipaddr,
        amount?: decimal,
        at: datetime,
        wait: duration,
        nested: { deep: Set<Set<String>> },
        shared: Shared,
    };
    entity Group in [Group];
    entity decimal;
    entity User in [Group, Root] = {
        name: String,
        level?: Long,
        admin: Bool,
        money: __cedar::decimal,
        mine: decimal,
        info: Info,
    } tags Set<String>;
    entity Color enum ["red", "dark \"blue\""];
    external entity Remote in [Group];
    action "all";
    action "view" in ["all", Other::Action::"read"] appliesTo {
        principal: [User],
        resource: [User, Other::Doc],
        context: Info,
    };
    action "inline" appliesTo {
        principal: User,
        resource: User,
        context: { "x-y": Long },
    };
    action "noContext" appliesTo { principal: User, resource: User };
}

namespace Other {
    entity Doc;
    action "read" appliesTo { principal: App::User, resource: Doc };
}
"#;

fn parse(src: &str) -> ir::Schema {
    let (fragment, warnings) = cedar_policy::SchemaFragment::from_cedarschema_str(src)
        .unwrap_or_else(|e| panic!("{e:?}\n{src}"));
    let _ = warnings.count();
    ir::Schema::from_json(&fragment.to_json_value().unwrap()).unwrap()
}

#[test]
fn round_trip() {
    let original = parse(SCHEMA);
    let printed = original.to_cedarschema();
    let reparsed = parse(&printed);
    assert_eq!(original, reparsed, "printed:\n{printed}");
    assert!(printed.contains("money: __cedar::decimal"), "{printed}");
    assert!(
        printed.contains("entity User in [Group, Root]"),
        "{printed}"
    );
    assert!(printed.contains("principal: [App::User]"), "{printed}");
    assert!(
        printed.contains("action \"view\" in [\"all\", Other::Action::\"read\"]"),
        "{printed}"
    );
    assert!(!printed.starts_with('\n'), "{printed}");
}
