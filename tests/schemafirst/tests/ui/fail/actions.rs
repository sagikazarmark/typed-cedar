use schemafirst::authz::schema::photo_app::{Album, Photo, User};

#[derive(typed_cedar::Action)]
#[cedar(schema = schemafirst::authz::schema, namespace = "PhotoApp", id = "viewPhoto")]
#[cedar(principal = [User, Album], resource = Photo, rename_all = "camelCase")]
struct View {
    authenticated: bool,
    source_ip: String,
}

#[derive(typed_cedar::Action)]
#[cedar(schema = schemafirst::authz::schema, namespace = "PhotoApp", id = "viewPhotos")]
#[cedar(principal = User, resource = Photo)]
struct Typo;

#[derive(typed_cedar::Action)]
#[cedar(schema = schemafirst::authz::schema, namespace = "PhotoApp", id = "readOnly")]
#[cedar(principal = User, resource = Photo)]
struct Group;

fn main() {}
