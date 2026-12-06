use typed_cedar::{Entity, EntityId, Uid};

#[derive(Entity)]
struct Team {
    #[cedar(id)]
    id: String,
}

#[derive(EntityId, Clone)]
#[cedar(entity = Team)]
struct TeamId(String);

#[derive(Entity)]
struct Org {
    #[cedar(id)]
    id: String,
}

// Parent types named by `Uid<X>` need nothing else.
#[derive(Entity)]
struct Member {
    #[cedar(id)]
    id: String,
    #[cedar(parent)]
    org: Uid<Org>,
}

// Id newtypes don't name the type in the tokens: list it in `member_of`.
#[derive(Entity)]
#[cedar(member_of = [Team])]
struct Listed {
    #[cedar(id)]
    id: String,
    #[cedar(parent)]
    teams: Vec<TeamId>,
}

#[derive(Entity)]
struct Unlisted {
    #[cedar(id)]
    id: String,
    #[cedar(parent)]
    teams: Vec<TeamId>,
}

fn main() {}
