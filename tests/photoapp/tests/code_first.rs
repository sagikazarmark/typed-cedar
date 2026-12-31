use std::collections::BTreeMap;

use photoapp::*;
use typed_cedar::{
    Authorizer, CedarAction, EntityType, Loader, Request, ToEntity, ToUid, Uid,
    testing::{self, CheckExt, Mode},
};

fn alice() -> User {
    User {
        id: UserId("alice".into()),
        groups: vec![Uid::new("7")],
        team: None,
        department: "eng".into(),
        job_level: 5,
        manager: None,
        address: Some(Address {
            street: "1 Main".into(),
            postal_code: "1000".into(),
            location: Some(GeoPoint { lat: 1, lon: 2 }),
        }),
        plan: Plan::EnterprisePlus,
        balance: Cents(100),
        labels: BTreeMap::from([("tier".into(), "gold".into())]),
        password_hash: "x".into(),
    }
}

fn bob() -> User {
    User {
        id: UserId("bob".into()),
        groups: vec![],
        labels: BTreeMap::new(),
        ..alice()
    }
}

fn photo(owner: &str, private: bool) -> Photo {
    Photo {
        id: "p1".into(),
        album: Uid::new("vacation"),
        owner: UserId(owner.into()),
        shared_with: vec![Uid::new("bob")],
        visibility: Visibility::Private,
        private,
        source: "10.0.0.1".parse().unwrap(),
        pins: vec![GeoPoint { lat: 0, lon: 0 }],
        creator: Uid::new("carol"),
    }
}

fn view() -> ViewPhoto {
    ViewPhoto {
        authenticated: true,
        source_ip: "10.0.0.1".parse().unwrap(),
    }
}

fn authz() -> Authorizer {
    let schema = schema().build_schema().unwrap_or_else(|e| panic!("{e}"));
    Authorizer::new(testing::load_policies("policies"), schema).unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn schema_snapshot() {
    testing::assert_schema_file(schema(), "photoapp.cedarschema");
    testing::assert_schema_file(schema(), "photoapp.cedarschema.json");
}

#[test]
fn generated_schema_text() {
    let text = schema().to_cedarschema().unwrap();
    for needle in [
        "namespace PhotoApp",
        "namespace Identity",
        "entity User in [UserGroup, Team]",
        "jobLevel: Long",
        "tags String",
        "entity Visibility enum [\"public\", \"private\"]",
        "type Address",
        "action \"viewPhoto\" in [\"readOnly\", \"photoActions\"]",
        "context: RequestInfo",
        "Identity::User",
    ] {
        assert!(text.contains(needle), "missing {needle:?} in:\n{text}");
    }
}

#[test]
fn type_names_and_uids() {
    assert_eq!(User::TYPE_NAME, "PhotoApp::User");
    assert_eq!(identity::User::TYPE_NAME, "Identity::User");
    assert_eq!(ServiceAccount::TYPE_NAME, "PhotoApp::ServiceAccount");
    assert_eq!(alice().uid().to_string(), r#"PhotoApp::User::"alice""#);
    assert_eq!(
        ViewPhoto::uid().to_string(),
        r#"PhotoApp::Action::"viewPhoto""#
    );
    assert_eq!(Visibility::Public.cedar_id(), "public");
    assert_eq!(Visibility::CEDAR_IDS, ["public", "private"]);
    let euid: cedar_policy::EntityUid = UserId("x".into()).into();
    assert_eq!(UserId::try_from(&euid).unwrap(), UserId("x".into()));
    let wrong: cedar_policy::EntityUid = Uid::<Team>::new("x").into();
    assert!(UserId::try_from(&wrong).is_err());
    let uid: Uid<User> = r#"PhotoApp::User::"alice""#.parse().unwrap();
    assert_eq!(uid.id(), "alice");
    assert_eq!(format!("{uid}"), r#"PhotoApp::User::"alice""#);
}

#[test]
fn entities_validate() {
    let schema = schema().build_schema().unwrap();
    let row = UserRow {
        id: "carol",
        dept: "ops",
        grade: 3,
        group_ids: vec![7, 8],
        plan: Plan::Free,
        balance: Cents(0),
    };
    testing::assert_valid(
        &schema,
        [alice().to_entity(), photo("alice", true).to_entity()],
    );
    testing::assert_valid(&schema, [row.to_entity()]);
    let e = row.to_entity();
    assert_eq!(e.uid().to_string(), r#"PhotoApp::User::"carol""#);
    let parents: Vec<String> = e
        .clone()
        .into_inner()
        .2
        .iter()
        .map(ToString::to_string)
        .collect();
    assert!(
        parents.contains(&r#"PhotoApp::UserGroup::"8""#.to_owned()),
        "{parents:?}"
    );
}

#[test]
fn authorization() {
    let authz = authz();
    let (alice, bob) = (alice(), bob());
    authz
        .check(&alice, view(), &photo("alice", true))
        .with_entity(&alice)
        .with_entity(&photo("alice", true))
        .assert_allowed();
    // Shared with bob through the action group, but private.
    let p = photo("alice", true);
    authz
        .check(&bob, view(), &p)
        .with_entity(&bob)
        .with_entity(&p)
        .assert_denied_by("block-private");
    let p = photo("alice", false);
    authz
        .check(&bob, view(), &p)
        .with_entity(&bob)
        .with_entity(&p)
        .assert_allowed();
    // Group membership via parents.
    authz
        .check(&alice, DeletePhoto, &p)
        .with_entity(&alice)
        .with_entity(&p)
        .assert_allowed();
    authz
        .check(&bob, DeletePhoto, &p)
        .with_entity(&bob)
        .with_entity(&p)
        .assert_denied();
    // Shared context type.
    let edit = |mfa| {
        EditPhoto(RequestInfo {
            source_ip: "1.2.3.4".parse().unwrap(),
            mfa,
        })
    };
    let mine = photo("alice", false);
    authz
        .check(&alice, edit(true), &mine)
        .with_entity(&alice)
        .with_entity(&mine)
        .assert_allowed();
    authz
        .check(&alice, edit(false), &mine)
        .with_entity(&alice)
        .with_entity(&mine)
        .assert_denied();
}

#[test]
fn cross_namespace_principal() {
    let authz = authz();
    let carol = identity::User {
        id: identity::UserId(1),
        org: Uid::new("acme"),
        display_name: "Carol".into(),
    };
    let mut p = photo("alice", false);
    p.creator = Uid::new("1");
    authz
        .check(&carol, view(), &p)
        .with_entity(&carol)
        .with_entity(&p)
        .assert_allowed();
}

#[test]
fn decision_details() {
    let authz = authz();
    let d = authz
        .check(&UserId("bob".into()), view(), &Uid::<Photo>::new("p1"))
        .decide()
        .unwrap();
    assert!(!d.is_allowed());
    // Neither principal nor resource were provided.
    assert_eq!(d.missing_entities().len(), 2, "{:?}", d.missing_entities());
    assert!(d.require_allow().is_err());
}

#[test]
fn loaders() {
    let authz = authz();
    let loader = Loader::new()
        .entity::<User, _, _>(|ids| {
            ids.iter()
                .filter_map(|id| match id.id() {
                    "alice" => Some(alice()),
                    "bob" => Some(bob()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        })
        .entity::<Photo, _, _>(|ids| {
            ids.iter()
                .map(|_| photo("alice", false))
                .collect::<Vec<_>>()
        });
    let d = authz
        .check(&UserId("bob".into()), view(), &Uid::<Photo>::new("p1"))
        .load_with(&loader)
        .unwrap()
        .decide()
        .unwrap();
    assert!(
        d.is_allowed(),
        "{:?}",
        d.errors().map(|e| e.to_string()).collect::<Vec<_>>()
    );
    assert!(d.missing_entities().is_empty());
}

#[test]
fn requests_and_action_sets() {
    let alice = alice();
    let p = photo("alice", false);
    let r = Request::new(&alice, view(), &p).with_entity(&alice);
    let cedar: &cedar_policy::Request = r.as_ref();
    assert_eq!(
        cedar.action().unwrap().to_string(),
        r#"PhotoApp::Action::"viewPhoto""#
    );
    let schema = schema().build_schema().unwrap();
    r.to_cedar_checked(&schema).unwrap();

    assert_eq!(
        PhotoAction::CEDAR_IDS,
        ["viewPhoto", "deletePhoto", "editPhoto", "commentOnPhoto"]
    );
    assert!(matches!(
        PhotoAction::from_id("deletePhoto"),
        Ok(PhotoAction::DeletePhoto(_))
    ));
    assert!(PhotoAction::from_id("viewPhoto").is_err());
    assert!(PhotoAction::from_id("nope").is_err());
    let a = PhotoAction::from_id_and_context(
        "commentOnPhoto",
        serde_json::json!({"sourceIp": "1.1.1.1", "mfa": true, "textLength": 4}),
    )
    .unwrap();
    assert_eq!(a.cedar_id(), "commentOnPhoto");
    let authz = authz();
    let d = authz
        .check_dyn(&alice, &a, &p)
        .with_entity(&alice)
        .with_entity(&p)
        .decide()
        .unwrap();
    assert!(!d.is_allowed());
    // appliesTo is checked at runtime for dynamic actions.
    let carol = identity::User {
        id: identity::UserId(1),
        org: Uid::new("acme"),
        display_name: "C".into(),
    };
    let err = authz.check_dyn(&carol, &a, &p).decide().unwrap_err();
    assert!(err.to_string().contains("commentOnPhoto"), "{err}");
}

#[test]
fn scenarios() {
    let authz = authz();
    let (alice, bob) = (alice(), bob());
    let private = photo("alice", true);
    let store = authz
        .entities()
        .with_entity(&alice)
        .with_entity(&bob)
        .with_entity(&private)
        .build()
        .unwrap();
    authz
        .check(&bob, view(), &private)
        .in_store(&store)
        .assert_denied();
    testing::scenarios(&authz)
        .deny(&bob, view(), &private)
        .allow(&alice, DeletePhoto, &private)
        .run();
}

#[test]
fn conformance() {
    // The snapshot conforms exactly; a superset schema conforms in Subset mode.
    let text = schema().to_cedarschema().unwrap();
    testing::assert_conforms(schema(), text.as_str(), Mode::Exact);
    let bigger = format!("{text}\nnamespace Extra {{ entity Thing; }}");
    testing::assert_conforms(schema(), bigger.as_str(), Mode::Subset);
    let err = testing::conforms(&schema(), bigger.as_str(), Mode::Exact).unwrap_err();
    assert!(err.report().contains("Extra::Thing"), "{err}");
    let broken = text.replace("jobLevel: Long", "jobLevel: String");
    let err = testing::conforms(&schema(), broken.as_str(), Mode::Subset).unwrap_err();
    assert!(err.report().contains("jobLevel"), "{err}");
    assert!(err.report().contains("photoapp::User"), "{err}");
}

#[test]
fn prebuilt_requests() {
    let authz = authz();
    let alice = alice();
    let p = photo("alice", true);
    // Full entities passed to `Request::new` travel with the request.
    authz
        .authorize(Request::new(&alice, view(), &p))
        .assert_allowed();
    let (cedar_request, entities) = Request::new(&alice, view(), &p).into_parts();
    assert_eq!(entities.len(), 2);
    let rebuilt = Request::from_parts(
        cedar_request.principal().unwrap().clone(),
        cedar_request.action().unwrap().clone(),
        cedar_request.resource().unwrap().clone(),
        cedar_request.context().unwrap().clone(),
    )
    .with_entities(entities);
    authz.authorize(rebuilt).assert_allowed();
}

fn block_on<F: std::future::Future>(f: F) -> F::Output {
    let mut f = std::pin::pin!(f);
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    loop {
        if let std::task::Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
    }
}

#[test]
fn async_loader() {
    let authz = authz();
    let loader = typed_cedar::AsyncLoader::new()
        .entity::<User, _, _, _>(|ids: Vec<Uid<User>>| async move {
            ids.iter()
                .filter(|id| id.id() == "alice")
                .map(|_| alice())
                .collect::<Vec<_>>()
        })
        .entity::<Photo, _, _, _>(|ids: Vec<Uid<Photo>>| async move {
            ids.iter().map(|_| photo("alice", true)).collect::<Vec<_>>()
        });
    let check = authz.check(&UserId("alice".into()), view(), &Uid::<Photo>::new("p1"));
    block_on(check.load_with_async(&loader))
        .unwrap()
        .assert_allowed();
    // Unknown principal: loaded as absent, reported as missing.
    let check = authz.check(&UserId("nobody".into()), view(), &Uid::<Photo>::new("p1"));
    let d = block_on(check.load_with_async(&loader))
        .unwrap()
        .decide()
        .unwrap();
    assert!(!d.is_allowed());
    assert_eq!(d.missing_entities().len(), 1, "{:?}", d.missing_entities());
}

#[test]
fn with_modules() {
    let album = Album {
        id: "a".into(),
        parent: None,
        region: Region(1),
        size: 4096,
    };
    let schema = schema().build_schema().unwrap();
    testing::assert_valid(&schema, [album.to_entity()]);
    let json = album.to_entity().to_json_value().unwrap();
    assert_eq!(json["attrs"]["region"], "eu-1", "{json}");
    assert_eq!(json["attrs"]["size"], 4096, "{json}");
    let text = photoapp::schema().to_cedarschema().unwrap();
    assert!(
        text.contains("region: String") && text.contains("size: Long"),
        "{text}"
    );
}

#[test]
fn external_only_needs_an_entity_name() {
    struct RemoteUser;
    impl EntityType for RemoteUser {
        const TYPE_NAME: &'static str = "Identity::RemoteUser";
    }

    let text = typed_cedar::SchemaBuilder::new()
        .external::<RemoteUser>()
        .to_cedarschema()
        .unwrap();
    assert!(text.contains("external entity RemoteUser;"), "{text}");
}

#[test]
fn external_types_and_fragments() {
    // PhotoApp's fragment declares Identity::User as external; the identity crate owns it.
    let photos = schema().external::<identity::User>();
    let text = photos.to_cedarschema().unwrap();
    assert!(text.contains("external entity User;"), "{text}");
    assert!(!text.contains("displayName"), "{text}");
    let identity = typed_cedar::SchemaBuilder::new().entity::<identity::User>();
    // Cedar links the external declaration to its definition.
    let linked = cedar_policy::Schema::schema_link_complete([
        photos.build_schema().unwrap(),
        identity.build_schema().unwrap(),
    ])
    .unwrap_or_else(|e| panic!("{e:?}"));
    let authz = Authorizer::new(testing::load_policies("policies"), linked)
        .unwrap_or_else(|e| panic!("{e}"));
    let carol = identity::User {
        id: identity::UserId(1),
        org: Uid::new("acme"),
        display_name: "Carol".into(),
    };
    let mut p = photo("alice", false);
    p.creator = Uid::new("1");
    authz
        .check(&carol, view(), &p)
        .with_entity(&carol)
        .with_entity(&p)
        .assert_allowed();
}
