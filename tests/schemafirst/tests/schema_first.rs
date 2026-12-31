use std::collections::BTreeMap;

use schemafirst::{authz::schema, ids::UserId, rows, structs};
use typed_cedar::{
    Action, Authorizer, CedarAction, Loader, SerdeContext, ToEntity, Uid,
    testing::{self, CheckExt, Mode},
};

const POLICIES: &str = r#"
permit (principal, action == PhotoApp::Action::"viewPhoto", resource)
when { resource.owner == principal && context.authenticated };

permit (principal, action == PhotoApp::Action::"editPhoto", resource)
when { context.mfa && principal.jobLevel >= 5 };

permit (principal in Tenant::"acme", action == PhotoApp::Action::"deletePhoto", resource);
"#;

fn authz() -> Authorizer {
    Authorizer::new(POLICIES.parse().unwrap(), schema::schema().clone())
        .unwrap_or_else(|e| panic!("{e}"))
}

fn row(id: &str, level: i64) -> rows::UserRow {
    rows::UserRow {
        id: id.into(),
        groups: vec![Uid::new("admins")],
        department: "eng".into(),
        job_level: level,
        manager: None,
        home: Some(rows::Home {
            city: "Paris".into(),
            zip: "75001".into(),
        }),
        kind: "staff".into(),
        balance: "12.5".parse().unwrap(),
        joined: "2024-01-01".parse().unwrap(),
        labels: BTreeMap::new(),
        password: "secret".into(),
    }
}

fn view() -> schema::photo_app::ViewPhoto {
    schema::photo_app::ViewPhoto {
        authenticated: true,
        source_ip: "10.0.0.1".parse().unwrap(),
    }
}

#[test]
fn generated_module() {
    assert!(schema::SCHEMA_SOURCE.contains("namespace PhotoApp"));
    assert_eq!(schema::photo_app::ViewPhoto::ID, "viewPhoto");
    assert_eq!(
        schema::billing::core::PayInvoice::uid().to_string(),
        r#"Billing::Core::Action::"pay-invoice""#
    );
    assert_eq!(
        schema::photo_app::Visibility::FriendsOnly.cedar_id(),
        "friends-only"
    );
    assert_eq!(
        schema::photo_app::Actions::CEDAR_IDS,
        ["deletePhoto", "editPhoto", "selectVisibility", "viewPhoto"]
    );
    assert!(matches!(
        schema::photo_app::Actions::from_id("deletePhoto"),
        Ok(schema::photo_app::Actions::DeletePhoto(_))
    ));
    assert_eq!(
        <structs::billing::Account as typed_cedar::EntityType>::TYPE_NAME,
        "Billing::Core::Account"
    );
}

#[test]
fn markers_and_rows() {
    let authz = authz();
    let alice: Uid<schema::photo_app::User> = Uid::new("alice");
    let photo = rows::PhotoSummary {
        id: "p1".into(),
        owner: alice.clone(),
    };
    // A partial view: Cedar validation needs every required attribute, so `private` and
    // `viewers` are missing and the store rejects it; a loader of full rows is the fix.
    let err = authz.check(&alice, view(), &photo).decide().unwrap_err();
    assert!(err.to_string().contains("entities"), "{err}");

    let photos = |ids: &[Uid<schema::photo_app::Photo>]| -> Vec<structs::photo_app::Photo> {
        ids.iter()
            .map(|id| structs::photo_app::Photo {
                id: id.id().to_owned(),
                parents: vec![],
                owner: UserId("alice".into()),
                private: true,
                viewers: vec![],
            })
            .collect()
    };
    let users = |ids: &[Uid<schema::photo_app::User>]| {
        ids.iter().map(|id| row(id.id(), 3)).collect::<Vec<_>>()
    };
    let loader = Loader::new()
        .entity::<schema::photo_app::User, _, _>(users)
        .entity::<schema::photo_app::Photo, _, _>(photos);
    let p1: Uid<schema::photo_app::Photo> = Uid::new("p1");
    authz
        .check(&alice, view(), &p1)
        .load_with(&loader)
        .unwrap()
        .assert_allowed();
    let bob: Uid<schema::photo_app::User> = Uid::new("bob");
    authz
        .check(&bob, view(), &p1)
        .load_with(&loader)
        .unwrap()
        .assert_denied();
}

#[test]
fn hybrid_rows_validate() {
    testing::assert_valid(schema::schema(), [row("alice", 1).to_entity()]);
}

#[test]
fn common_type_context() {
    let authz = authz();
    let senior = row("alice", 7);
    let junior = row("bob", 2);
    let p1: Uid<schema::photo_app::Photo> = Uid::new("p1");
    let edit = |mfa| {
        schema::photo_app::EditPhoto(schema::photo_app::RequestInfo {
            mfa,
            source_ip: "1.1.1.1".parse().unwrap(),
        })
    };
    authz.check(&senior, edit(true), &p1).assert_allowed();
    authz.check(&senior, edit(false), &p1).assert_denied();
    authz.check(&junior, edit(true), &p1).assert_denied();
}

#[test]
fn own_action_type() {
    let authz = authz();
    let alice = row("alice", 1);
    let photo = structs::photo_app::Photo {
        id: "p1".into(),
        parents: vec![],
        owner: UserId("alice".into()),
        private: false,
        viewers: vec![],
    };
    let action = rows::View {
        authenticated: true,
        source_ip: "127.0.0.1".parse().unwrap(),
    };
    let p1: Uid<schema::photo_app::Photo> = Uid::new("p1");
    // Entity data from the other generated module: same Cedar type, so it serves at runtime.
    authz
        .check(&alice, action, &p1)
        .with_entity(&photo)
        .assert_allowed();
}

#[test]
fn serde_context() {
    #[derive(serde::Serialize)]
    struct Ctx {
        authenticated: bool,
        #[serde(rename = "sourceIp")]
        source_ip: String,
    }
    let authz = authz();
    let alice = row("alice", 1);
    let photo = structs::photo_app::Photo {
        id: "p1".into(),
        parents: vec![],
        owner: UserId("alice".into()),
        private: false,
        viewers: vec![],
    };
    let ctx = SerdeContext(Ctx {
        authenticated: true,
        source_ip: "10.1.1.1".into(),
    });
    authz
        .check_with_context(&alice, schema::photo_app::ViewPhoto::uid(), ctx, &photo)
        .assert_allowed();
    // The schema types the context at runtime.
    let bad = SerdeContext(serde_json::json!({ "authenticated": "yes", "sourceIp": "10.1.1.1" }));
    assert!(
        authz
            .check_with_context(&alice, schema::photo_app::ViewPhoto::uid(), bad, &photo)
            .decide()
            .is_err()
    );
}

#[test]
fn ancestors_across_namespaces() {
    let authz = authz();
    let alice = structs::photo_app::User {
        id: UserId("alice".into()),
        parents: vec![Uid::new("admins")],
        balance: "1.0".parse().unwrap(),
        department: "eng".into(),
        home: None,
        job_level: 1,
        joined: "2020-02-02T10:00:00Z".parse().unwrap(),
        manager: None,
        type_: "staff".into(),
        tags: BTreeMap::new(),
    };
    let p1: Uid<structs::photo_app::Photo> = Uid::new("p1");
    let group = |ids: &[Uid<schema::photo_app::UserGroup>]| -> Vec<GroupRow> {
        ids.iter()
            .map(|i| GroupRow {
                id: i.id().to_owned(),
            })
            .collect()
    };
    let loader = Loader::new().entity::<schema::photo_app::UserGroup, _, _>(group);
    let photo = structs::photo_app::Photo {
        id: "p1".into(),
        parents: vec![],
        owner: UserId("bob".into()),
        private: false,
        viewers: vec![],
    };
    // alice's parent group is loaded, then its parent tenant (computed by `GroupRow`).
    authz
        .check(&alice, structs::photo_app::DeletePhoto, &p1)
        .with_entity(&photo)
        .load_with(&loader)
        .unwrap()
        .assert_allowed();
    // The resource type needs a loader unless it's provided.
    let err = authz
        .check(&alice, structs::photo_app::DeletePhoto, &p1)
        .load_with(&loader)
        .unwrap_err();
    assert!(err.to_string().contains("PhotoApp::Photo"), "{err}");
}

/// A user group whose parent is always tenant `acme`.
#[derive(typed_cedar::Entity)]
#[cedar(schema = schemafirst::authz::schema, entity = schema::photo_app::UserGroup, parents = Self::tenant)]
struct GroupRow {
    #[cedar(id)]
    id: String,
}

impl GroupRow {
    fn tenant(&self) -> impl Iterator<Item = typed_cedar::ParentUid<schema::photo_app::UserGroup>> {
        std::iter::once(Uid::<schema::Tenant>::new("acme").into())
    }
}

#[test]
fn generated_types_conform() {
    // The derives on generated structs describe the schema they came from.
    let code = structs::photo_app::Actions::schema().merge(structs::billing::Actions::schema());
    let schema = testing::load_schema("schema/photoapp.cedarschema");
    testing::assert_conforms(code, &schema, Mode::Subset);
}

#[test]
fn checked_in_file_is_current() {
    // The CI guard for checked-in code (build.rs also regenerates it here).
    typed_cedar_build::Config::new()
        .schema("photoapp", "schema/photoapp.cedarschema")
        .entity_structs(true)
        .id_type("PhotoApp::User", "crate::ids::UserId")
        .derive_for("PhotoApp::RequestInfo", ["serde::Deserialize"])
        .module_name("Billing::Core", "billing")
        .out_file("src/structs.rs")
        .check()
        .unwrap();
    // Different options: the copy is stale (unless TYPED_CEDAR_UPDATE rewrites it).
    let copy = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("structs.rs");
    std::fs::copy("src/structs.rs", &copy).unwrap();
    let stale = typed_cedar_build::Config::new()
        .schema("photoapp", "schema/photoapp.cedarschema")
        .out_file(&copy)
        .check();
    if std::env::var_os(typed_cedar_build::UPDATE_ENV).is_none() {
        let err = stale.unwrap_err().to_string();
        assert!(
            err.contains("out of date") && err.contains("first difference"),
            "{err}"
        );
    }
}

#[test]
fn ui() {
    let t = trybuild::TestCases::new();
    t.pass("tests/ui/pass/*.rs");
    t.compile_fail("tests/ui/fail/*.rs");
}
