//! Schema-first (generated code) and hybrid (own structs checked against the schema).

pub mod authz {
    #[typed_cedar::schema("photoapp")]
    pub mod schema {}
}

/// The checked-in variant, with entity structs.
pub mod structs;

pub mod ids {
    #[derive(typed_cedar::EntityId, Clone, Debug, PartialEq, Eq, Hash)]
    #[cedar(entity = crate::structs::photo_app::User)]
    pub struct UserId(pub String);
}

pub mod rows {
    //! Hybrid: own structs checked against the schema (crate default `schema`).

    use std::collections::BTreeMap;

    use typed_cedar::{
        Action, Entity, Uid,
        types::{Datetime, Decimal},
    };

    use crate::authz::schema::{Label, photo_app::*};

    #[derive(typed_cedar::Record, Clone, Debug)]
    pub struct Home {
        pub city: String,
        pub zip: String,
    }

    #[derive(Entity, Clone, Debug)]
    #[cedar(entity = User, rename_all = "camelCase")]
    pub struct UserRow {
        #[cedar(id)]
        pub id: String,
        #[cedar(parent)]
        pub groups: Vec<Uid<UserGroup>>,
        pub department: String,
        pub job_level: i64,
        pub manager: Option<Uid<User>>,
        pub home: Option<Home>,
        #[cedar(rename = "type")]
        pub kind: Label,
        pub balance: Decimal,
        pub joined: Datetime,
        #[cedar(tags)]
        pub labels: BTreeMap<String, String>,
        #[cedar(skip)]
        pub password: String,
    }

    /// A partial view: attributes left out on purpose.
    #[derive(Entity, Clone, Debug)]
    #[cedar(entity = Photo, partial)]
    pub struct PhotoSummary {
        #[cedar(id)]
        pub id: String,
        pub owner: Uid<User>,
    }

    #[derive(Action, Clone, Debug)]
    #[cedar(id = "viewPhoto", namespace = "PhotoApp", principal = User, resource = Photo, rename_all = "camelCase")]
    pub struct View {
        pub authenticated: bool,
        pub source_ip: std::net::IpAddr,
    }
}
