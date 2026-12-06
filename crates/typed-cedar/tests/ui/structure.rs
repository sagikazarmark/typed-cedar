use std::collections::BTreeMap;

#[derive(typed_cedar::Entity)]
struct NoId {
    name: String,
}

#[derive(typed_cedar::Entity)]
struct TwoTags {
    #[cedar(id)]
    id: String,
    #[cedar(tags)]
    a: BTreeMap<String, String>,
    #[cedar(tags)]
    b: BTreeMap<String, String>,
}

#[derive(typed_cedar::Entity)]
#[cedar(rename_all = "camelcase")]
struct BadRule {
    #[cedar(id)]
    id: String,
}

typed_cedar::entity_type!(pub Photo);

#[derive(typed_cedar::Action)]
#[cedar(principals = [Photo], resource = Photo)]
struct Typo;

#[derive(typed_cedar::Action)]
#[cedar(resource = Photo)]
struct NoPrincipal;

fn main() {}
