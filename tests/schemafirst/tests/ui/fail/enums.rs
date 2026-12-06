#[derive(typed_cedar::Entity, Clone, Copy)]
#[cedar(schema = schemafirst::authz::schema, name = "PhotoApp::Visibility", rename_all = "lowercase")]
enum Visibility {
    Public,
    Privat,
}

#[derive(typed_cedar::Entity)]
#[cedar(schema = schemafirst::authz::schema, entity = Usr)]
struct Unknown {
    #[cedar(id)]
    id: String,
}

use schemafirst::authz::schema::photo_app::User as Usr2;

fn main() {
    let _ = std::marker::PhantomData::<Usr2>;
}
