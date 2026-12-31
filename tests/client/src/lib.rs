//! A client sharing code-first and schema-first types with the server tests.
//! Build this package separately so the server doesn't enable `engine`.

use identity::User;
use schemafirst::authz::schema::photo_app;
use typed_cedar::{Action, Entity, EntityType, ResourceOf, Uid};

#[derive(Entity)]
#[cedar(name = "Docs::Document")]
pub struct Document {
    #[cedar(id)]
    pub id: String,
    pub owner: Uid<User>,
}

#[derive(Action)]
#[cedar(namespace = "Docs", id = "delete", principal = User, resource = Document)]
pub struct DeleteDocument {
    pub authenticated: bool,
}

// Handwritten metadata stays valid even when another crate enables the engine.
pub struct File;
impl EntityType for File {
    const TYPE_NAME: &'static str = "Docs::File";
}
impl typed_cedar::StandardEntity for File {}

pub struct ReadFile;
impl Action for ReadFile {
    const NAMESPACE: &'static str = "Docs";
    const ID: &'static str = "read";
}
impl ResourceOf<ReadFile> for File {}

// File deliberately has neither a schema description nor a Cedar conversion.
#[derive(Action)]
#[cedar(metadata_only, principal = User, resource = File)]
pub struct Preview;

/// The server supplies the principal and context.
///
/// ```compile_fail,E0277
/// use client::{check_target, DeleteDocument};
/// let user = typed_cedar::Uid::<identity::User>::new("alice");
/// check_target::<DeleteDocument, _>(&user);
/// ```
///
/// ```compile_fail
/// use schemafirst::authz::schema::photo_app::Visibility;
/// let _ = typed_cedar::Uid::<Visibility>::new("not-in-the-schema");
/// ```
pub fn check_target<A: Action, R: ResourceOf<A>>(
    resource: &Uid<R>,
) -> (&'static str, &'static str, &'static str, &str) {
    (A::NAMESPACE, A::ID, R::TYPE_NAME, resource.id())
}

/// Hybrid checks still catch mismatched field types hidden behind aliases.
///
/// ```compile_fail,E0277
/// use schemafirst::authz::schema::photo_app::Photo;
/// type Flag = String;
/// #[derive(typed_cedar::Entity)]
/// #[cedar(schema = schemafirst::authz::schema, entity = Photo, partial)]
/// struct PhotoRow {
///     #[cedar(id)]
///     id: String,
///     private: Flag, // the schema declares Bool
/// }
/// ```
pub fn view_photo(
    photo: &Uid<photo_app::Photo>,
) -> (&'static str, &'static str, &'static str, &str) {
    check_target::<photo_app::ViewPhoto, _>(photo)
}

#[cfg(test)]
mod tests {
    use super::*;
    use typed_cedar::{ParentOf, PrincipalOf};

    #[test]
    fn code_first() {
        fn principal<P: PrincipalOf<DeleteDocument>, G: ParentOf<P>>() {}
        principal::<User, identity::Org>();
        let id = Uid::<Document>::new("report\"1");
        let json = serde_json::to_string(&id).unwrap();
        assert_eq!(json, r#""report\"1""#);
        assert_eq!(serde_json::from_str::<Uid<Document>>(&json).unwrap(), id);
        assert_eq!(
            check_target::<DeleteDocument, _>(&id),
            ("Docs", "delete", "Docs::Document", "report\"1")
        );
        let file = Uid::<File>::new("7");
        assert_eq!(check_target::<ReadFile, _>(&file).2, "Docs::File");
        assert_eq!(check_target::<Preview, _>(&file).2, "Docs::File");
    }

    #[test]
    fn schema_first() {
        fn roles<P: PrincipalOf<photo_app::ViewPhoto>, G: ParentOf<P>>() {}
        roles::<photo_app::User, photo_app::UserGroup>();
        let photo = Uid::<photo_app::Photo>::new("view.jpg");
        assert_eq!(
            view_photo(&photo),
            ("PhotoApp", "viewPhoto", "PhotoApp::Photo", "view.jpg")
        );
        let id: Uid<schemafirst::structs::photo_app::User> =
            schemafirst::ids::UserId("alice".into()).into();
        assert_eq!(id.id(), "alice");
        assert!("other".parse::<photo_app::Visibility>().is_err());
    }
}
