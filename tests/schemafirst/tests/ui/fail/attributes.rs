use typed_cedar::{Entity, Uid};
use schemafirst::authz::schema::photo_app::{Photo, User};

#[derive(Entity)]
#[cedar(schema = schemafirst::authz::schema, entity = Photo)]
struct PhotoRow {
    #[cedar(id)]
    id: String,
    owner: Option<Uid<User>>,
    privat: bool,
    viewers: Vec<String>,
}

fn main() {}
