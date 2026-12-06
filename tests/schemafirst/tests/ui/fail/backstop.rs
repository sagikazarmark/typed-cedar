//! Types the macro can't see through: rustc proves them.

use typed_cedar::{Entity, Uid};
use schemafirst::authz::schema::photo_app::{Album, Photo, User};

type Flag = String;

#[derive(typed_cedar::CedarValue)]
struct Count(i64);

#[derive(Entity)]
#[cedar(schema = schemafirst::authz::schema, entity = Photo)]
struct PhotoRow {
    #[cedar(id)]
    id: String,
    owner: Uid<Album>,
    private: Flag,
    viewers: Vec<Count>,
}

fn main() {
    let _ = std::marker::PhantomData::<User>;
}
