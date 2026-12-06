use typed_cedar::Entity;
use schemafirst::authz::schema::photo_app::User;

#[derive(Entity)]
#[cedar(schema = schemafirst::authz::schema, entity = User, rename_all = "camelCase")]
struct UserRow {
    #[cedar(id)]
    id: String,
    department: String,
    manager: schemafirst::authz::schema::photo_app::User,
}

fn main() {}
