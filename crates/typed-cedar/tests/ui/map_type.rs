use std::collections::HashMap;

#[derive(typed_cedar::Entity)]
struct User {
    #[cedar(id)]
    id: String,
    prefs: HashMap<String, String>,
}

fn main() {}
