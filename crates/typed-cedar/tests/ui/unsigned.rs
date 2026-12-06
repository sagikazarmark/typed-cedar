#[derive(typed_cedar::Entity)]
struct File {
    #[cedar(id)]
    id: String,
    bytes: u64,
    ratio: f64,
    maybe: Option<Option<String>>,
}

fn main() {}
