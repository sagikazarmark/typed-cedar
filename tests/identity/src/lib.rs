//! A shared entities crate (namespace `Identity` from its own Cargo metadata).

use typed_cedar::{Entity, EntityId, Uid};

typed_cedar::entity_type!(pub Org);

#[derive(EntityId, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cedar(entity = User)]
pub struct UserId(pub u64);

/// A person.
#[derive(Entity, Clone, Debug)]
#[cedar(rename_all = "camelCase")]
pub struct User {
    #[cedar(id)]
    pub id: UserId,
    #[cedar(parent)]
    pub org: Uid<Org>,
    pub display_name: String,
}
