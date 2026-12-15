use portinel_manifest::manifest_schema;
use serde_json::{Value, json};

#[test]
fn checked_in_schema_matches_the_generated_schema() {
    let checked_in = include_str!("../../../schema/portinel.schema.json");
    let generated = serde_json::to_string_pretty(&manifest_schema()).unwrap();
    assert_eq!(
        checked_in,
        format!("{generated}\n"),
        "run cargo run --quiet -p portinel-manifest --bin generate-manifest-schema > schema/portinel.schema.json"
    );
}

#[test]
fn schema_describes_the_version_and_static_constraints() {
    let schema = serde_json::to_value(manifest_schema()).unwrap();
    assert_eq!(schema["additionalProperties"], false);
    assert_eq!(schema["properties"]["version"]["minimum"], 1);
    assert_eq!(schema["properties"]["version"]["maximum"], 1);
    assert_eq!(schema["$defs"]["Service"]["additionalProperties"], false);
    assert_eq!(
        schema["$defs"]["Service"]["properties"]["start"]["minItems"],
        1
    );
    assert_eq!(
        schema["$defs"]["Panel"]["oneOf"][0]["required"],
        json!(["blocks"])
    );
    assert_eq!(
        schema["$defs"]["Panel"]["oneOf"][1]["required"],
        json!(["source"])
    );
    assert_ne!(schema["$defs"]["Block"], Value::Null);
}
