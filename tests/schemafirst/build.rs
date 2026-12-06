fn main() {
    typed_cedar_build::Config::new()
        .schema("photoapp", "schema/photoapp.cedarschema")
        .compile()
        .unwrap();
    // The same schema with entity structs, checked in.
    typed_cedar_build::Config::new()
        .schema("photoapp", "schema/photoapp.cedarschema")
        .entity_structs(true)
        .id_type("PhotoApp::User", "crate::ids::UserId")
        .derive_for("PhotoApp::RequestInfo", ["serde::Deserialize"])
        .module_name("Billing::Core", "billing")
        .out_file("src/structs.rs")
        .generate()
        .unwrap();
}
