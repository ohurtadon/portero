use std::fs;
use std::path::Path;

use portinel_manifest::{Block, ManifestError, TrustHash, ValidatedManifest, parse_manifest};
use serde_json::{Value, json};

const FIXTURE_SECRET: &str = "fixture-private-value";

fn fixture() -> Value {
    json!({
        "version": 1,
        "services": [{
            "id": "web",
            "name": "Web",
            "kind": "process",
            "start": ["my-server", "run", "dev"],
            "stop": ["my-server", "stop"],
            "env": {"PROJECT_MODE": "example"}
        }]
    })
}

fn error(input: &Value, root: &Path) -> ManifestError {
    parse_manifest(&input.to_string(), root)
        .err()
        .expect("invalid manifest")
}

fn validated(input: &Value, root: &Path) -> ValidatedManifest {
    parse_manifest(&input.to_string(), root).unwrap()
}

#[test]
fn validates_the_design_example_and_preserves_display_order() {
    let repository = tempfile::tempdir().unwrap();
    fs::create_dir(repository.path().join("infra")).unwrap();
    let design = include_str!("../../../docs/DESIGN.md");
    let example = design
        .split("### 5.1 The `portinel.json` manifest")
        .nth(1)
        .unwrap()
        .split("```json\n")
        .nth(1)
        .unwrap()
        .split("```")
        .next()
        .unwrap();
    let manifest = parse_manifest(example, repository.path()).unwrap();
    assert_eq!(manifest.manifest().project.as_ref().unwrap().name, "My App");
    assert_eq!(manifest.manifest().services[0].id, "web");
    assert_eq!(manifest.manifest().services[1].components[2].id, "adminer");
    assert_eq!(
        manifest.service_directory(1),
        Some(manifest.repository().join("infra").as_path())
    );
    assert_eq!(manifest.service_directory(2), None);
}

#[test]
fn reports_unknown_and_missing_fields_with_a_source_position() {
    let root = tempfile::tempdir().unwrap();
    let mut input = fixture();
    input["services"][0]["unexpected"] = json!("fixture");
    let decoded = parse_manifest(&serde_json::to_string_pretty(&input).unwrap(), root.path())
        .err()
        .unwrap();
    assert_eq!(decoded.field(), "$.services[0]");
    assert!(
        decoded
            .position()
            .is_some_and(|(line, column)| line > 1 && column > 0)
    );
    assert!(decoded.to_string().contains("unknown field"));

    let mut input = fixture();
    input["services"][0]
        .as_object_mut()
        .unwrap()
        .remove("start");
    let decoded = error(&input, root.path());
    assert_eq!(decoded.field(), "$.services[0]");
    assert!(decoded.to_string().contains("required field"));
}

#[test]
fn rejects_duplicate_json_keys_and_trailing_content() {
    let root = tempfile::tempdir().unwrap();
    let input = fixture().to_string().replace(
        r#""PROJECT_MODE":"example""#,
        r#""PROJECT_MODE":"first","PROJECT_MODE":"second""#,
    );
    let duplicate = parse_manifest(&input, root.path()).err().unwrap();
    assert_eq!(duplicate.field(), "$.services[0].env");
    assert!(duplicate.to_string().contains("duplicate JSON key"));
    let trailing = format!("{} {{}}", fixture());
    let trailing = parse_manifest(&trailing, root.path()).err().unwrap();
    assert_eq!(trailing.field(), "$");
    assert!(trailing.position().is_some());
}

#[test]
fn rejects_bad_versions_commands_and_environment_entries() {
    let root = tempfile::tempdir().unwrap();
    for (key, value, field) in [
        ("start", json!([]), "$.services[0].start"),
        ("start", json!([" "]), "$.services[0].start"),
        (
            "start",
            json!(["my-server", "\0"]),
            "$.services[0].start[1]",
        ),
        ("stop", json!([]), "$.services[0].stop"),
        (
            "env",
            json!({"INVALID=NAME": "example"}),
            "$.services[0].env",
        ),
    ] {
        let mut input = fixture();
        input["services"][0][key] = value;
        assert_eq!(error(&input, root.path()).field(), field);
    }
    let mut input = fixture();
    input["version"] = json!(2);
    assert_eq!(error(&input, root.path()).field(), "$.version");
}

#[test]
fn rejects_duplicate_ids_in_each_collection() {
    let root = tempfile::tempdir().unwrap();
    let mut input = fixture();
    let service = input["services"][0].clone();
    input["services"].as_array_mut().unwrap().push(service);
    assert_eq!(error(&input, root.path()).field(), "$.services[1].id");

    let mut input = fixture();
    input["services"][0]["kind"] = json!("stack");
    input["services"][0]["components"] = json!([
        {"id": "database", "name": "Database", "port": 5432},
        {"id": "database", "name": "Replica", "port": 5433}
    ]);
    assert_eq!(
        error(&input, root.path()).field(),
        "$.services[0].components[1].id"
    );

    let mut input = fixture();
    input["panels"] = json!([
        {"id":"links","title":"Links","blocks":[]}, {"id":"links","title":"Links","blocks":[]}
    ]);
    assert_eq!(error(&input, root.path()).field(), "$.panels[1].id");
}

#[test]
fn validates_service_component_and_block_urls() {
    let root = tempfile::tempdir().unwrap();
    let mut input = fixture();
    input["services"][0]["url"] = json!("HTTPS://example.test/path");
    validated(&input, root.path());
    for value in [
        "javascript:example",
        "https://",
        "ftp://example.test",
        "http:example.test",
        "http://example.test/\n",
    ] {
        input["services"][0]["url"] = json!(value);
        assert_eq!(error(&input, root.path()).field(), "$.services[0].url");
    }
    input["services"][0]["url"] = Value::Null;
    input["services"][0]["kind"] = json!("stack");
    input["services"][0]["components"] =
        json!([{"id":"db","name":"Database","port":5432,"url":"file:///example"}]);
    assert_eq!(
        error(&input, root.path()).field(),
        "$.services[0].components[0].url"
    );

    let mut input = fixture();
    input["panels"] = json!([{"id":"links","title":"Links","blocks":[{"type":"link","label":"Open","url":"file:///example"}]}]);
    assert_eq!(
        error(&input, root.path()).field(),
        "$.panels[0].blocks[0].url"
    );
}

#[test]
fn checks_fixed_panels_and_typed_blocks() {
    let root = tempfile::tempdir().unwrap();
    let mut input = fixture();
    input["panels"] = json!([{"id":"links","title":"Links","blocks":[
        {"type":"text","text":"Example"},
        {"type":"kv","items":[["Status","Ready"]]},
        {"type":"table","columns":["PIN"],"rows":[["fixture"]],"secret_columns":["PIN"]},
        {"type":"link","label":"Local","url":"http://localhost:3000"},
        {"type":"badge","text":"Ready","tone":"ok"},
        {"type":"secret","label":"Example","value":"fixture"}
    ]}]);
    let manifest = validated(&input, root.path());
    assert!(matches!(
        manifest.manifest().panels[0].blocks.as_ref().unwrap()[5],
        Block::Secret { .. }
    ));
    input["panels"][0]["blocks"][0]["text"] = json!("a".repeat(2001));
    assert_eq!(
        error(&input, root.path()).field(),
        "$.panels[0].blocks[0].text"
    );
    input["panels"][0]["source"] = json!("example.json");
    assert_eq!(error(&input, root.path()).field(), "$.panels[0]");
    input["panels"][0]["blocks"] = Value::Null;
    input["panels"][0]["source"] = json!("../example.json");
    assert_eq!(error(&input, root.path()).field(), "$.panels[0].source");
}

#[test]
fn errors_redact_invalid_commands_environment_values_and_secret_blocks() {
    let root = tempfile::tempdir().unwrap();
    let mut bad_command = fixture();
    bad_command["services"][0]["start"] = json!(FIXTURE_SECRET);
    let mut bad_env = fixture();
    bad_env["services"][0]["env"] = json!({"KEY": {"other": FIXTURE_SECRET}});
    let mut bad_secret = fixture();
    bad_secret["panels"] = json!([{"id":"tests","title":"Tests","blocks":[{"type":"secret","label":"Example","value":[FIXTURE_SECRET]}]}]);
    for input in [bad_command, bad_env, bad_secret] {
        let err = error(&input, root.path());
        assert!(!err.to_string().contains(FIXTURE_SECRET));
        assert!(!format!("{err:?}").contains(FIXTURE_SECRET));
    }
}

#[test]
fn resolves_internal_parent_components_and_rejects_escaping_or_missing_directories() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("my-app");
    fs::create_dir_all(root.join("services")).unwrap();
    fs::create_dir(temp.path().join("my-app-other")).unwrap();
    let mut input = fixture();
    input["services"][0]["cwd"] = json!("services/..");
    let resolved = validated(&input, &root);
    assert_eq!(resolved.service_directory(0), Some(resolved.repository()));
    for path in [
        json!("../my-app-other"),
        json!(root),
        json!("missing"),
        json!(""),
    ] {
        input["services"][0]["cwd"] = path;
        assert_eq!(error(&input, &root).field(), "$.services[0].cwd");
    }
}

#[test]
#[cfg(unix)]
fn revalidates_symlink_targets_and_rejects_paths_outside_the_repository() {
    use std::os::unix::fs::symlink;

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("my-app");
    for directory in [
        root.join("first"),
        root.join("second"),
        temp.path().join("my-app-other"),
    ] {
        fs::create_dir_all(directory).unwrap();
    }
    let selected = root.join("current");
    symlink("first", &selected).unwrap();
    let mut input = fixture();
    input["services"][0]["cwd"] = json!("current");
    let first = validated(&input, &root).trust_hash();
    fs::remove_file(&selected).unwrap();
    symlink("second", &selected).unwrap();
    assert_ne!(first, validated(&input, &root).trust_hash());
    fs::remove_file(&selected).unwrap();
    symlink("../my-app-other", &selected).unwrap();
    assert_eq!(error(&input, &root).field(), "$.services[0].cwd");

    let mut input = fixture();
    input["panels"] = json!([{"id":"links","title":"Links","source":"current/example.json"}]);
    assert_eq!(error(&input, &root).field(), "$.panels[0].source");
}

#[test]
fn hash_changes_for_every_executable_field() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("other")).unwrap();
    let original = validated(&fixture(), root.path()).trust_hash();
    for (key, replacement) in [
        ("id", json!("other")),
        ("cwd", json!("other")),
        ("start", json!(["my-server", "dev", "run"])),
        ("start", json!(["my-server", "run dev"])),
        ("stop", json!(["my-server", "halt"])),
        ("stop", Value::Null),
        ("env", json!({"PROJECT_MODE":"other"})),
        ("kind", json!("stack")),
    ] {
        let mut edited = fixture();
        edited["services"][0][key] = replacement;
        assert_ne!(
            original,
            validated(&edited, root.path()).trust_hash(),
            "{key}"
        );
    }
}

#[test]
fn hash_ignores_display_changes_and_normalizes_defaults_and_order() {
    let root = tempfile::tempdir().unwrap();
    let mut original = fixture();
    original["services"][0]["env"] = json!({"B":"example-2","A":"example-1"});
    original["services"].as_array_mut().unwrap().push(json!({
        "id": "worker", "kind": "process", "name": "Worker", "start": ["my-worker"]
    }));
    let mut edited = original.clone();
    edited["project"] = json!({"name":"Example"});
    edited["panels"] = json!([{"id":"links","title":"Links","source":"links.json"}]);
    edited["services"][0]["name"] = json!("Different");
    edited["services"][0]["url"] = json!("https://example.test");
    edited["services"][0]["cwd"] = json!("./");
    edited["services"][1]["env"] = json!({});
    edited["services"].as_array_mut().unwrap().reverse();

    let before = validated(&original, root.path()).trust_hash();
    assert_eq!(before, validated(&edited, root.path()).trust_hash());
    let reversed_keys = original.to_string().replace(
        r#""A":"example-1","B":"example-2""#,
        r#""B":"example-2","A":"example-1""#,
    );
    assert_eq!(
        before,
        parse_manifest(&reversed_keys, root.path())
            .unwrap()
            .trust_hash()
    );
}

#[test]
fn trust_hash_is_stable_for_a_known_v1_fixture() {
    let root = tempfile::tempdir().unwrap();
    let digest: TrustHash = validated(&fixture(), root.path()).trust_hash();
    assert_eq!(digest.as_bytes().len(), 32);
    assert_eq!(
        digest.to_string(),
        "c6b1413dcceb84d663e56180c18a1f4f3e08d2c0b37ca8900a028441f24e8e96"
    );
}
