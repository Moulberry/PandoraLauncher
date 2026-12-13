use schema::fabric_mod::FabricModJson;

#[test]
fn parses_size_map_icon() {
    let json = r#"{
        "schemaVersion": 1,
        "id": "example",
        "version": "1.0.0",
        "name": "Example",
        "authors": ["Example"],
        "icon": {
            "32": "example_32.png",
            "512": "example.png"
        }
    }"#;

    serde_json::from_str::<FabricModJson>(json).unwrap();
}
