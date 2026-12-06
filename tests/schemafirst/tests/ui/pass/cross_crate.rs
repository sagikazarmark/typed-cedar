//! A downstream crate (no build.rs) checks its own structs against the schema.

use typed_cedar::{Entity, Uid};
use schemafirst::authz::schema::photo_app::{Album, Photo, User};

#[derive(Entity)]
#[cedar(schema = schemafirst::authz::schema, entity = Photo)]
struct PhotoRow {
    #[cedar(id)]
    id: String,
    #[cedar(parent)]
    album: Option<Uid<Album>>,
    owner: Uid<User>,
    private: bool,
    viewers: Vec<Uid<User>>,
}

fn main() {
    let _ = PhotoRow { id: "p".into(), album: None, owner: Uid::new("a"), private: false, viewers: vec![] };
}
