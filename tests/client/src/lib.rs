//! A client sharing code-first and schema-first types with the server tests.
//! Build this package separately so the server doesn't enable `engine`.

use identity::User;
use schemafirst::authz::schema::photo_app;
use schemafirst::authz::schema::photo_app::ReadOnly;
use typed_cedar::{Action, Entity, EntityType, ResourceOf, Uid};

#[derive(Entity)]
#[cedar(member_of = [Folder])]
pub struct Folder {
    #[cedar(id)]
    pub id: String,
    #[cedar(parent)]
    pub parent: Option<Box<Self>>,
}

#[derive(Entity)]
#[cedar(name = "Docs::Document")]
pub struct Document {
    #[cedar(id)]
    pub id: String,
    pub owner: Uid<User>,
}

/// An action parent must be an action or a group, even in a client build.
///
/// ```compile_fail,E0277
/// #[derive(typed_cedar::ActionGroup)]
/// #[cedar(member_of = [identity::User])]
/// struct InvalidGroup;
/// ```
#[derive(typed_cedar::ActionGroup)]
#[cedar(member_of = [ReadOnly])]
pub struct DocumentViews;

/// ```compile_fail,E0425
/// #[derive(typed_cedar::Action)]
/// #[cedar(principal = identity::User, resource = client::Document, member_of = [Typo])]
/// struct InvalidAction;
/// ```
#[derive(Action)]
#[cedar(namespace = "Docs", id = "delete", principal = User, resource = Document, member_of = [DocumentViews])]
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

    #[test]
    fn generated_enum_references() {
        use photo_app::{SelectVisibility, Visibility};
        let action = SelectVisibility {
            previous: Visibility::FriendsOnly.into(),
        };
        assert_eq!(action.previous.id(), "friends-only");
        let target = Uid::from(Visibility::Public);
        assert_eq!(
            check_target::<SelectVisibility, _>(&target),
            (
                "PhotoApp",
                "selectVisibility",
                "PhotoApp::Visibility",
                "public"
            )
        );
    }

    #[test]
    fn parsing_an_action_needing_context() {
        let err = photo_app::Actions::from_id("viewPhoto").unwrap_err();
        assert_eq!(err.to_string(), r#"action "viewPhoto" requires a context"#);
    }
}
