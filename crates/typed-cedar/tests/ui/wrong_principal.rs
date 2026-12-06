use typed_cedar::{Action, ActionGroup, Authorizer, Uid};

typed_cedar::entity_type!(pub User; pub Photo);

#[derive(Action)]
#[cedar(principal = User, resource = Photo)]
struct ViewPhoto;

#[derive(ActionGroup)]
struct ReadOnly;

fn check(authz: &Authorizer) {
    let alice: Uid<User> = Uid::new("alice");
    let photo: Uid<Photo> = Uid::new("p");
    let _ = authz.check(&photo, ViewPhoto, &alice);
    let _ = authz.check(&alice, ReadOnly, &photo);
}

fn main() {}
