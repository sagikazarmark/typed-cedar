//! The PhotoApp domain from the examples, code-first (namespace `PhotoApp` from Cargo metadata).

use std::collections::BTreeMap;

use typed_cedar::{
    Action, ActionGroup, ActionSet, CedarValue, Entity, EntityId, ParentUid, Record, Uid,
};

typed_cedar::entity_type!(pub UserGroup);
typed_cedar::entity_type!(pub Team);
typed_cedar::entity_type!(pub ServiceAccount = "PhotoApp::ServiceAccount");

#[derive(EntityId, Clone, Debug, PartialEq, Eq, Hash)]
#[cedar(entity = User)]
pub struct UserId(pub String);

#[derive(Record, Clone, Debug)]
pub struct GeoPoint {
    pub lat: i64,
    pub lon: i64,
}

/// A postal address.
#[derive(Record, Clone, Debug)]
#[cedar(common_type, rename_all = "camelCase")]
pub struct Address {
    pub street: String,
    pub postal_code: String,
    pub location: Option<GeoPoint>,
}

#[derive(CedarValue, Clone, Copy, Debug)]
#[cedar(as_string, rename_all = "kebab-case")]
pub enum Plan {
    Free,
    EnterprisePlus,
}

#[derive(CedarValue, Clone, Copy, Debug)]
pub struct Cents(pub i64);

/// A person using PhotoApp.
#[derive(Entity, Clone, Debug)]
#[cedar(rename_all = "camelCase")]
pub struct User {
    #[cedar(id)]
    pub id: UserId,
    #[cedar(parent)]
    pub groups: Vec<Uid<UserGroup>>,
    #[cedar(parent)]
    pub team: Option<Uid<Team>>,
    pub department: String,
    pub job_level: i64,
    pub manager: Option<UserId>,
    pub address: Option<Address>,
    pub plan: Plan,
    pub balance: Cents,
    #[cedar(tags)]
    pub labels: BTreeMap<String, String>,
    #[cedar(skip)]
    pub password_hash: String,
}

#[derive(Entity, Clone, Copy, Debug, PartialEq, Eq)]
#[cedar(rename_all = "lowercase")]
pub enum Visibility {
    Public,
    Private,
}

/// A foreign-like type without `CedarValue`, mapped with `with`.
#[derive(Clone, Copy, Debug)]
pub struct Region(pub u8);

impl std::fmt::Display for Region {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "eu-{}", self.0)
    }
}

/// A `with` module mapping a foreign type to a Cedar `Long`.
pub mod cedar_bytes {
    pub type Kind = typed_cedar::kinds::Long;

    pub fn to_expr(bytes: &u64) -> cedar_policy::RestrictedExpression {
        cedar_policy::RestrictedExpression::new_long(i64::try_from(*bytes).unwrap_or(i64::MAX))
    }
}

#[derive(Entity, Clone, Debug)]
pub struct Album {
    #[cedar(id)]
    pub id: String,
    #[cedar(parent)]
    pub parent: Option<Uid<Album>>,
    #[cedar(with = typed_cedar::with::display)]
    pub region: Region,
    #[cedar(with = cedar_bytes)]
    pub size: u64,
}

#[derive(Entity, Clone, Debug)]
#[cedar(rename_all = "camelCase")]
pub struct Photo {
    #[cedar(id)]
    pub id: String,
    #[cedar(parent)]
    pub album: Uid<Album>,
    pub owner: UserId,
    pub shared_with: Vec<Uid<User>>,
    pub visibility: Visibility,
    pub private: bool,
    pub source: std::net::IpAddr,
    pub pins: Vec<GeoPoint>,
    pub creator: Uid<identity::User>,
}

/// A view: a DB row for `User` with computed parents and attributes.
#[derive(Entity, Clone, Debug)]
#[cedar(entity = User, rename_all = "camelCase", parents = Self::parents)]
#[cedar(attr(name = "jobLevel", with = Self::level))]
#[cedar(attr(name = "department", with = Self::department))]
pub struct UserRow<'a> {
    #[cedar(id)]
    pub id: &'a str,
    #[cedar(skip)]
    pub dept: &'a str,
    #[cedar(skip)]
    pub grade: i32,
    #[cedar(skip)]
    pub group_ids: Vec<i64>,
    pub plan: Plan,
    pub balance: Cents,
}

impl UserRow<'_> {
    fn parents(&self) -> impl Iterator<Item = ParentUid<User>> + '_ {
        self.group_ids
            .iter()
            .map(|g| Uid::<UserGroup>::new(g.to_string()).into())
    }

    fn level(&self) -> i64 {
        i64::from(self.grade)
    }

    fn department(&self) -> &str {
        self.dept
    }
}

#[derive(Record, Clone, Debug, serde::Deserialize)]
#[cedar(common_type, rename_all = "camelCase")]
#[serde(rename_all = "camelCase")]
pub struct RequestInfo {
    pub source_ip: std::net::IpAddr,
    pub mfa: bool,
}

#[derive(ActionGroup)]
#[cedar(id = "readOnly")]
pub struct ReadOnly;

#[derive(ActionGroup)]
#[cedar(id = "all")]
pub struct AllActions;

#[derive(ActionGroup)]
#[cedar(id = "photoActions", member_of = [AllActions])]
pub struct PhotoActions;

#[derive(Action, Clone, Debug, serde::Deserialize)]
#[cedar(id = "viewPhoto", principal = [User, ServiceAccount, identity::User], resource = Photo)]
#[cedar(member_of = [ReadOnly, PhotoActions], rename_all = "camelCase")]
#[serde(rename_all = "camelCase")]
pub struct ViewPhoto {
    pub authenticated: bool,
    pub source_ip: std::net::IpAddr,
}

#[derive(Action, Clone, Debug, serde::Deserialize)]
#[cedar(id = "deletePhoto", principal = User, resource = Photo, member_of = [PhotoActions])]
pub struct DeletePhoto;

#[derive(Action, Clone, Debug, serde::Deserialize)]
#[cedar(id = "editPhoto", principal = User, resource = Photo, context = RequestInfo)]
pub struct EditPhoto(pub RequestInfo);

#[derive(Action, Clone, Debug, serde::Deserialize)]
#[cedar(id = "commentOnPhoto", principal = User, resource = Photo, rename_all = "camelCase")]
#[serde(rename_all = "camelCase")]
pub struct CommentOnPhoto {
    #[cedar(flatten)]
    #[serde(flatten)]
    pub info: RequestInfo,
    pub text_length: i64,
}

#[derive(ActionSet, Clone, Debug)]
pub enum PhotoAction {
    ViewPhoto(ViewPhoto),
    DeletePhoto(DeletePhoto),
    EditPhoto(EditPhoto),
    CommentOnPhoto(CommentOnPhoto),
}

/// The schema of this crate.
pub fn schema() -> typed_cedar::SchemaBuilder {
    PhotoAction::schema()
}
