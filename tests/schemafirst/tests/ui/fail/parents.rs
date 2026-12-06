use schemafirst::structs::photo_app::{Album, User};
use typed_cedar::Uid;

#[derive(typed_cedar::Entity)]
#[cedar(schema = schemafirst::structs, entity = User, partial)]
struct UserRow {
    #[cedar(id)]
    id: String,
    #[cedar(parent)]
    albums: Vec<Uid<Album>>,
}

fn main() {}
