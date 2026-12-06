#[derive(typed_cedar::Entity)]
enum Color {
    Red,
    Custom(String),
}

fn main() {}
