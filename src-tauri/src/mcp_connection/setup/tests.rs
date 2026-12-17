use super::*;

const ENDPOINT: &str = "http://127.0.0.1:37241/mcp";

fn project(directory: &Path, client: Client) -> Target {
    Target {
        client,
        scope: "project".into(),
        project_path: directory.display().to_string(),
    }
}

#[test]
fn project_preview_is_read_only_and_write_creates_only_the_target_file() {
    for client in [Client::Codex, Client::Minimax, Client::Antigravity] {
        let root = tempfile::tempdir().unwrap();
        let target = project(root.path(), client);
        let staged = preview(&target, ENDPOINT).unwrap();
        assert_eq!(staged.action, "create");
        assert!(staged.snippet.contains(ENDPOINT));
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
        assert_eq!(
            apply(&target, ENDPOINT, &staged.revision).unwrap().action,
            "configured"
        );
        assert_eq!(preview(&target, ENDPOINT).unwrap().server_name, "knowtrace");
        assert!(apply(&target, ENDPOINT, &staged.revision).is_err());
    }
}

#[test]
fn antigravity_preserves_other_servers_and_writes_streamable_http() {
    let root = tempfile::tempdir().unwrap();
    let target = project(root.path(), Client::Antigravity);
    let path = target.path().unwrap();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let existing = r#"{"mcpServers":{"existing":{"command":"tool"}},"vendorSetting":true}"#;
    fs::write(&path, existing).unwrap();
    let staged = preview(&target, ENDPOINT).unwrap();
    assert!(staged.snippet.contains("serverUrl"));
    assert_eq!(fs::read_to_string(&path).unwrap(), existing);
    assert_eq!(
        apply(&target, ENDPOINT, &staged.revision).unwrap().action,
        "configured"
    );
    let saved: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(saved["mcpServers"]["knowtrace"]["serverUrl"], ENDPOINT);
    assert_eq!(saved["mcpServers"]["existing"]["command"], "tool");
    assert_eq!(saved["vendorSetting"], true);
}

#[test]
fn codex_preserves_comments_other_servers_and_same_name_conflicts() {
    let root = tempfile::tempdir().unwrap();
    let target = project(root.path(), Client::Codex);
    fs::create_dir(root.path().join(".codex")).unwrap();
    let path = target.path().unwrap();
    let original = "# Keep this comment\r\nmodel = 'original' # keep\r\n\r\n[mcp_servers.knowtrace]\r\ncommand = 'other'\r\n";
    fs::write(&path, original).unwrap();
    let staged = preview(&target, ENDPOINT).unwrap();
    assert_eq!(staged.server_name, "knowtrace-2");
    assert_eq!(staged.action, "append");
    apply(&target, ENDPOINT, &staged.revision).unwrap();
    let updated = fs::read_to_string(&path).unwrap();
    assert!(updated.starts_with(original));
    assert_eq!(
        preview(&target, ENDPOINT).unwrap().server_name,
        "knowtrace-2"
    );
    let parsed = updated.parse::<DocumentMut>().unwrap();
    assert_eq!(
        parsed["mcp_servers"]["knowtrace-2"]["url"].as_str(),
        Some(ENDPOINT)
    );

    for input in [
        "mcp_servers = { another = {command='other'} }\n",
        "mcp_servers.another.command = 'other'\n",
    ] {
        let (_, _, text) = codex_edit(input, ENDPOINT).unwrap();
        let parsed = text.unwrap().parse::<DocumentMut>().unwrap();
        assert_eq!(
            parsed["mcp_servers"]["another"]["command"].as_str(),
            Some("other")
        );
        assert_eq!(
            parsed["mcp_servers"]["knowtrace"]["url"].as_str(),
            Some(ENDPOINT)
        );
    }
}

#[test]
fn minimax_preserves_raw_fields_and_detects_existing_connection() {
    let root = tempfile::tempdir().unwrap();
    let target = project(root.path(), Client::Minimax);
    let path = target.path().unwrap();
    let original = "{\r\n  \"mcpServers\": {\"knowtrace\": {\"type\":\"http\",\"url\":\"https://example.com\"}},\r\n  \"other\": 0.123456789123456789\r\n}\r\n";
    fs::write(&path, original).unwrap();
    let staged = preview(&target, ENDPOINT).unwrap();
    assert_eq!(staged.server_name, "knowtrace-2");
    apply(&target, ENDPOINT, &staged.revision).unwrap();
    let updated = fs::read_to_string(&path).unwrap();
    assert!(updated.contains("\"knowtrace\": {\"type\":\"http\",\"url\":\"https://example.com\"}"));
    assert!(updated.ends_with("  \"other\": 0.123456789123456789\r\n}\r\n"));
    let parsed: serde_json::Value = serde_json::from_str(&updated).unwrap();
    assert_eq!(parsed["mcpServers"]["knowtrace-2"]["url"], ENDPOINT);
    assert_eq!(preview(&target, ENDPOINT).unwrap().action, "configured");
}

#[test]
fn changed_inputs_and_invalid_config_leave_existing_file_intact() {
    let root = tempfile::tempdir().unwrap();
    let target = project(root.path(), Client::Minimax);
    let path = target.path().unwrap();
    fs::write(&path, "{}\n").unwrap();
    let staged = preview(&target, ENDPOINT).unwrap();
    assert!(apply(&target, "http://127.0.0.1:1111/mcp", &staged.revision).is_err());
    fs::write(&path, "{\"userChange\": true}\n").unwrap();
    assert!(apply(&target, ENDPOINT, &staged.revision).is_err());
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "{\"userChange\": true}\n"
    );
    fs::write(&path, "{\"mcpServers\": false}\n").unwrap();
    assert!(preview(&target, ENDPOINT).is_err());
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "{\"mcpServers\": false}\n"
    );
}
