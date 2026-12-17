use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CliInfo {
    pub path: String,
    pub version: String,
    pub login_status: String,
}

fn executable(path: &Path) -> Result<PathBuf, String> {
    let resolved = path
        .canonicalize()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let lower = resolved.to_string_lossy().to_lowercase();
    if lower.contains(".app/") || lower.ends_with(".app") {
        return Err("不能使用桌面应用内置的 Codex CLI".into());
    }
    if !resolved.is_file() {
        return Err("请选择 Codex CLI 程序文件".into());
    }
    if lower.ends_with(".cmd") || lower.ends_with(".bat") {
        let script = std::fs::read_to_string(&resolved)
            .map_err(|e| e.to_string())?
            .to_lowercase()
            .replace('\\', "/");
        if !script.contains("node_modules/@openai/codex/bin/codex.js") || script.contains(".app/") {
            return Err("无法确认启动脚本指向独立安装的 Codex CLI".into());
        }
        let target = resolved
            .parent()
            .ok_or("无法解析启动脚本")?
            .join("node_modules/@openai/codex/bin/codex.js");
        return executable(&target);
    }
    let mut file = std::fs::File::open(&resolved).map_err(|e| e.to_string())?;
    let mut prefix = [0u8; 2];
    if file.read(&mut prefix).map_err(|e| e.to_string())? == 2 && &prefix == b"#!" {
        let mut script = String::new();
        file.read_to_string(&mut script)
            .map_err(|e| e.to_string())?;
        let script = script.to_lowercase();
        if script.contains(".app/") || script.contains(".app\\\\") {
            return Err("启动脚本指向桌面应用内置 CLI".into());
        }
        let normalized = lower.replace('\\', "/");
        if !normalized.contains("/node_modules/@openai/codex/") {
            return Err("无法确认启动脚本指向独立安装的 Codex CLI".into());
        }
        let (package, triple) = match (std::env::consts::OS, std::env::consts::ARCH) {
            ("macos", "aarch64") => ("codex-darwin-arm64", "aarch64-apple-darwin"),
            ("macos", "x86_64") => ("codex-darwin-x64", "x86_64-apple-darwin"),
            ("linux", "aarch64") => ("codex-linux-arm64", "aarch64-unknown-linux-musl"),
            ("linux", "x86_64") => ("codex-linux-x64", "x86_64-unknown-linux-musl"),
            ("windows", "aarch64") => ("codex-win32-arm64", "aarch64-pc-windows-msvc"),
            ("windows", "x86_64") => ("codex-win32-x64", "x86_64-pc-windows-msvc"),
            _ => return Err("当前平台不受 Codex CLI 支持".into()),
        };
        let binary = if cfg!(windows) { "codex.exe" } else { "codex" };
        let vendor_suffix = format!("vendor/{triple}/bin/{binary}");
        let package_root = resolved
            .parent()
            .and_then(Path::parent)
            .ok_or("无法解析 Codex 包")?;
        let local = package_root.join(&vendor_suffix);
        let target = std::iter::once(local)
            .chain(package_root.ancestors().map(|parent| {
                parent
                    .join("node_modules/@openai")
                    .join(package)
                    .join(&vendor_suffix)
            }))
            .find(|path| path.is_file())
            .ok_or("找不到独立 Codex CLI 实际程序")?;
        return executable(&target);
    }
    Ok(resolved)
}

pub fn inspect(path: &str) -> Result<CliInfo, String> {
    let executable = executable(Path::new(path))?;
    let version = Command::new(&executable)
        .arg("--version")
        .output()
        .map_err(|e| e.to_string())?;
    if !version.status.success() {
        return Err(format!(
            "CLI 版本检查失败：{}",
            String::from_utf8_lossy(&version.stderr).trim()
        ));
    }
    let version = String::from_utf8_lossy(&version.stdout).trim().to_owned();
    if !version.to_lowercase().contains("codex") {
        return Err("所选程序不是 Codex CLI".into());
    }
    let help = Command::new(&executable)
        .args(["exec", "--help"])
        .output()
        .map_err(|e| e.to_string())?;
    let help_text = String::from_utf8_lossy(&help.stdout);
    if !help.status.success()
        || [
            "--ephemeral",
            "--json",
            "--output-schema",
            "--output-last-message",
        ]
        .iter()
        .any(|flag| !help_text.contains(flag))
    {
        return Err("Codex CLI 版本不支持归档所需能力，请更新独立安装".into());
    }
    let login = Command::new(&executable)
        .args(["login", "status"])
        .output()
        .map_err(|e| e.to_string())?;
    let output = if login.stdout.is_empty() {
        &login.stderr
    } else {
        &login.stdout
    };
    Ok(CliInfo {
        path: executable.display().to_string(),
        version,
        login_status: String::from_utf8_lossy(output).trim().to_string(),
    })
}

pub fn scan() -> Vec<CliInfo> {
    let names: &[&str] = if cfg!(windows) {
        &["codex.exe", "codex.cmd", "codex.bat"]
    } else {
        &["codex"]
    };
    let mut seen = HashSet::new();
    cli_search_directories()
        .into_iter()
        .flat_map(|directory| names.iter().map(move |name| directory.join(name)))
        .filter_map(|path| inspect(path.to_str()?).ok())
        .filter(|info| seen.insert(info.path.clone()))
        .collect()
}

pub(crate) fn cli_search_directories() -> Vec<PathBuf> {
    let mut directories: Vec<PathBuf> =
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect();
    if let Some(home) = dirs::home_dir() {
        directories.extend([
            home.join(".local/bin"),
            home.join(".cargo/bin"),
            home.join(".npm-global/bin"),
            home.join(".volta/bin"),
        ]);
        for (base, suffix) in [
            (home.join(".nvm/versions/node"), "bin"),
            (
                home.join(".local/share/fnm/node-versions"),
                "installation/bin",
            ),
        ] {
            if let Ok(entries) = std::fs::read_dir(base) {
                directories.extend(
                    entries
                        .filter_map(Result::ok)
                        .map(|entry| entry.path().join(suffix)),
                );
            }
        }
        if cfg!(windows) {
            directories.push(home.join("AppData/Roaming/npm"));
        }
    }
    directories.extend([
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ]);
    directories
}

pub fn models(path: &str) -> Result<Vec<String>, String> {
    let path = executable(Path::new(path))?;
    models_process(&path)
}
fn models_process(path: &Path) -> Result<Vec<String>, String> {
    let mut child = Command::new(path)
        .args(["app-server", "--listen", "stdio://"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let result = (|| {
        let mut stdin = child.stdin.take().ok_or("无法连接 CLI")?;
        let stdout = child.stdout.take().ok_or("无法读取 CLI 输出")?;
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        let receive = |id: i64| -> Result<Value, String> {
            loop {
                let line = receiver
                    .recv_timeout(std::time::Duration::from_secs(15))
                    .map_err(|_| "CLI 模型列表读取超时或进程已退出".to_string())?
                    .map_err(|e| e.to_string())?;
                let Ok(value) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if value["id"] == id {
                    if let Some(error) = value.get("error") {
                        return Err(format!("CLI 请求失败：{}", error));
                    }
                    return value
                        .get("result")
                        .cloned()
                        .ok_or_else(|| "CLI 响应缺少 result".into());
                }
            }
        };
        writeln!(stdin, "{}", json!({"method":"initialize","id":1,"params":{"clientInfo":{"name":"knowtrace","version":"0.3.0"},"capabilities":{}}})).map_err(|e| e.to_string())?;
        receive(1)?;
        writeln!(stdin, "{}", json!({"method":"initialized"})).map_err(|e| e.to_string())?;
        let mut result = Vec::new();
        let mut cursor: Option<String> = None;
        let mut cursors = HashSet::new();
        let mut id = 2;
        loop {
            writeln!(
                stdin,
                "{}",
                json!({"method":"model/list","id":id,"params":{"limit":100,"cursor":cursor}})
            )
            .map_err(|e| e.to_string())?;
            let page = receive(id)?;
            let models = page
                .get("data")
                .and_then(Value::as_array)
                .ok_or("CLI 未返回有效模型列表")?;
            result.extend(models.iter().filter_map(|item| {
                item["model"]
                    .as_str()
                    .or_else(|| item["id"].as_str())
                    .map(str::to_string)
            }));
            cursor = page
                .get("nextCursor")
                .and_then(Value::as_str)
                .map(str::to_string);
            let Some(next) = &cursor else { break };
            if !cursors.insert(next.clone()) {
                return Err("CLI 返回重复分页游标".into());
            }
            id += 1;
        }
        result.sort();
        result.dedup();
        Ok(result)
    })();
    let _ = child.kill();
    let _ = child.wait();
    if let Err(error) = result {
        let mut stderr = String::new();
        if let Some(mut output) = child.stderr.take() {
            let _ = output.read_to_string(&mut stderr);
        }
        let detail = stderr.trim();
        Err(if detail.is_empty() {
            error
        } else {
            format!("{error}：{detail}")
        })
    } else {
        result
    }
}

pub struct CliExtraction {
    pub content: String,
    pub usage: Option<crate::model_api::ApiUsage>,
    #[cfg(test)]
    pub usage_event: Option<Value>,
}
pub struct CliError {
    pub message: String,
    pub usage: Option<crate::model_api::ApiUsage>,
}
impl From<String> for CliError {
    fn from(message: String) -> Self {
        Self {
            message,
            usage: None,
        }
    }
}

pub fn extract(path: &str, model: &str, prompt: &str) -> Result<CliExtraction, CliError> {
    let path = executable(Path::new(path)).map_err(CliError::from)?;
    extract_process(&path, model, prompt)
}
fn prepare_home(destination: &Path) -> Result<(), String> {
    let source = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|home| home.join(".codex")))
        .ok_or("无法定位 Codex 配置")?;
    prepare_home_from(&source, destination)
}
fn prepare_home_from(source: &Path, destination: &Path) -> Result<(), String> {
    std::fs::create_dir_all(destination).map_err(|e| e.to_string())?;
    match std::fs::copy(source.join("auth.json"), destination.join("auth.json")) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("无法准备 CLI 登录：{error}")),
    }
    let config = match std::fs::read_to_string(source.join("config.toml")) {
        Ok(contents) => contents
            .parse::<toml::Value>()
            .map_err(|e| format!("Codex 配置格式无效：{e}"))?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("无法读取 Codex 配置：{error}")),
    };
    let allowed = [
        "model",
        "model_provider",
        "model_providers",
        "model_reasoning_effort",
        "model_reasoning_summary",
        "model_verbosity",
        "model_context_window",
        "model_auto_compact_token_limit",
        "service_tier",
        "profile",
        "profiles",
        "cli_auth_credentials_store",
        "preferred_auth_method",
        "forced_login_method",
        "forced_chatgpt_workspace_id",
    ];
    let mut config = config.as_table().cloned().ok_or("Codex 配置不是 TOML 表")?;
    config.retain(|key, _| allowed.contains(&key));
    if let Some(profiles) = config
        .get_mut("profiles")
        .and_then(toml::Value::as_table_mut)
    {
        for profile in profiles
            .iter_mut()
            .filter_map(|(_, value)| value.as_table_mut())
        {
            profile.retain(|key, _| allowed.contains(&key) && key != "profiles");
        }
    }
    std::fs::write(
        destination.join("config.toml"),
        toml::to_string(&config).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())
}

pub(crate) fn extract_process(
    path: &Path,
    model: &str,
    prompt: &str,
) -> Result<CliExtraction, CliError> {
    let temp = tempfile::tempdir().map_err(|e| CliError::from(e.to_string()))?;
    let home = temp.path().join("home");
    prepare_home(&home).map_err(CliError::from)?;
    let output_path = temp.path().join("result.json");
    let schema_path = temp.path().join("schema.json");
    let nullable_string = json!({"type":["string","null"]});
    let string_array = json!({"type":"array","items":{"type":"string"}});
    let schema = json!({"type":"object","properties":{"memories":{"type":"array","items":{"type":"object","properties":{
        "op":{"type":"string","enum":["create","update"]},"target_id":nullable_string,"repository_id":nullable_string,"title":{"type":"string"},"kind":{"type":"string"},"summary":{"type":"string"},"details":{"type":"string"},"evidence":{"type":"string"},"tags":string_array,"code_paths":string_array,"related_ids":string_array,"related_indices":{"type":"array","items":{"type":"integer"}},"priority":nullable_string,"priority_reason":nullable_string,"conclusion_change":nullable_string,"file_paths":string_array,"supersedes":string_array
    },"required":["op","target_id","repository_id","title","kind","summary","details","evidence","tags","code_paths","related_ids","related_indices","priority","priority_reason","conclusion_change","file_paths","supersedes"],"additionalProperties":false}}},"required":["memories"],"additionalProperties":false});
    std::fs::write(&schema_path, schema.to_string()).map_err(|e| CliError::from(e.to_string()))?;
    let mut command = Command::new(path);
    command
        .current_dir(temp.path())
        .env("CODEX_HOME", home)
        .args([
            "exec",
            "--ephemeral",
            "--skip-git-repo-check",
            "--sandbox",
            "read-only",
            "--json",
            "--output-schema",
        ])
        .arg(schema_path)
        .arg("--output-last-message")
        .arg(&output_path);
    if !model.trim().is_empty() {
        command.args(["--model", model.trim()]);
    }
    command.args([
        "-c",
        "features.shell_tool=false",
        "-c",
        "web_search=disabled",
    ]);
    let mut child = command
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| CliError::from(e.to_string()))?;
    child
        .stdin
        .take()
        .ok_or_else(|| CliError::from("无法传入归档材料".to_string()))?
        .write_all(prompt.as_bytes())
        .map_err(|e| CliError::from(e.to_string()))?;
    let output = child
        .wait_with_output()
        .map_err(|e| CliError::from(e.to_string()))?;
    let usage_event = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|event| event.get("usage").is_some())
        .last();
    let usage = usage_event.as_ref().and_then(|event| {
        let usage = event.get("usage")?;
        Some(crate::model_api::ApiUsage {
            input_tokens: usage.get("input_tokens")?.as_u64()?,
            output_tokens: usage.get("output_tokens")?.as_u64()?,
            reported: true,
        })
    });
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let message = if !stderr.is_empty() {
            stderr
        } else {
            let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !stdout.is_empty() {
                stdout.lines().last().unwrap_or(&stdout).to_string()
            } else {
                format!("Codex CLI 退出失败（{}）", output.status)
            }
        };
        return Err(CliError { message, usage });
    }
    let content = std::fs::read_to_string(output_path).map_err(|e| CliError {
        message: format!("无法读取 CLI 结果：{e}"),
        usage: usage.clone(),
    })?;
    Ok(CliExtraction {
        content,
        usage,
        #[cfg(test)]
        usage_event,
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CliTestResult {
    pub success: bool,
    pub message: String,
    pub usage: Option<crate::model_api::ApiUsage>,
}

pub fn test(path: &str, model: &str) -> CliTestResult {
    match extract(path, model, "只输出 JSON 对象：{\"memories\":[]}") {
        Ok(output) => {
            let valid = serde_json::from_str::<Value>(&output.content)
                .is_ok_and(|value| value["memories"].is_array());
            CliTestResult {
                success: valid,
                message: if valid {
                    "当前模型测试成功".into()
                } else {
                    "CLI 未返回有效的 memories 数组".into()
                },
                usage: output.usage,
            }
        }
        Err(error) => CliTestResult {
            success: false,
            message: error.message,
            usage: error.usage,
        },
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    fn fixture(script: &str) -> (tempfile::TempDir, String) {
        let root = tempfile::tempdir().unwrap();
        let bin = root.path().join("node_modules/@openai/codex/bin/codex.js");
        std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
        std::fs::write(&bin, script).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        (root, bin.display().to_string())
    }
    #[test]
    fn reads_all_catalog_pages_after_initialize() {
        let (_root, path) = fixture(
            r##"#!/usr/bin/env python3
import sys,json
for line in sys.stdin:
    req=json.loads(line)
    if req.get('method')=='initialize': print(json.dumps({'id':req['id'],'result':{}}),flush=True)
    if req.get('method')=='model/list':
        cursor=req['params'].get('cursor')
        data={'data':[{'model':'second' if cursor else 'first'}],'nextCursor':None if cursor else 'next'}
        print(json.dumps({'id':req['id'],'result':data}),flush=True)
"##,
        );
        assert_eq!(
            super::models_process(std::path::Path::new(&path)).unwrap(),
            vec!["first", "second"]
        );
    }
    #[test]
    fn reports_usage_on_failed_execution() {
        let (_root, path) = fixture(
            r##"#!/usr/bin/env python3
import sys,json
print(json.dumps({'type':'turn.completed','usage':{'input_tokens':17,'output_tokens':4}}))
print('failed',file=sys.stderr)
sys.exit(1)
"##,
        );
        let error = match super::extract_process(std::path::Path::new(&path), "", "test") {
            Err(e) => e,
            Ok(_) => panic!("expected failure"),
        };
        assert!(error.message.contains("failed"));
        assert_eq!(error.usage.unwrap().input_tokens, 17);
    }
    #[test]
    fn failed_execution_without_stderr_returns_non_empty_message() {
        let (_root, path) = fixture(
            r##"#!/usr/bin/env python3
import sys
sys.exit(2)
"##,
        );
        let error = match super::extract_process(std::path::Path::new(&path), "", "test") {
            Err(e) => e,
            Ok(_) => panic!("expected failure"),
        };
        assert!(!error.message.is_empty());
    }
    #[test]
    fn isolated_home_keeps_model_provider_and_excludes_tools() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source");
        let dest = temp.path().join("destination");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("auth.json"), "test-auth").unwrap();
        std::fs::write(
            source.join("config.toml"),
            r#"model = "chosen"
model_provider = "local"
notify = ["bad"]
[model_providers.local]
base_url = "https://example.com/v1"
[mcp_servers.bad]
command = "bad"
[profiles.dev]
model = "other"
[profiles.dev.mcp_servers.bad]
command = "bad"
"#,
        )
        .unwrap();
        super::prepare_home_from(&source, &dest).unwrap();
        let config: toml::Value = std::fs::read_to_string(dest.join("config.toml"))
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(config["model"].as_str(), Some("chosen"));
        assert_eq!(
            config["model_providers"]["local"]["base_url"].as_str(),
            Some("https://example.com/v1")
        );
        assert_eq!(config["profiles"]["dev"]["model"].as_str(), Some("other"));
        assert!(config.get("mcp_servers").is_none());
        assert!(config.get("notify").is_none());
        assert!(config["profiles"]["dev"].get("mcp_servers").is_none());
        assert_eq!(
            std::fs::read_to_string(dest.join("auth.json")).unwrap(),
            "test-auth"
        );
    }
    #[test]
    fn rejects_symlink_to_desktop_bundle() {
        let root = tempfile::tempdir().unwrap();
        let bundled = root.path().join("Desktop.app/Contents/MacOS/codex");
        std::fs::create_dir_all(bundled.parent().unwrap()).unwrap();
        std::fs::write(&bundled, "binary").unwrap();
        let link = root.path().join("codex");
        std::os::unix::fs::symlink(&bundled, &link).unwrap();
        assert!(super::executable(&link).unwrap_err().contains("桌面应用"));
    }
    #[test]
    fn refuses_unverified_dynamic_launcher() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("codex");
        std::fs::write(&path, "#!/bin/sh\nexec \"$CODEX_PATH\" \"$@\"\n").unwrap();
        assert!(super::executable(&path).unwrap_err().contains("无法确认"));
    }
    #[test]
    #[ignore = "requires a separately installed and authenticated official Codex CLI"]
    fn live_independent_cli() {
        let path = std::env::var("KNOWTRACE_TEST_CODEX").unwrap();
        let info = super::inspect(&path).unwrap();
        eprintln!(
            "path: {}; version: {}; login: {}",
            info.path, info.version, info.login_status
        );
        if std::env::var_os("KNOWTRACE_INSPECT_ONLY").is_some() {
            return;
        }
        let models = super::models(&path).unwrap();
        eprintln!(
            "catalog count: {}; requested model available: {}",
            models.len(),
            models.iter().any(|model| model == "gpt-6.1-terra")
        );
        if models.iter().any(|model| model == "gpt-6.1-terra") {
            let sessions = crate::codex::default_codex_directory();
            fn rollout_paths(
                path: &std::path::Path,
                paths: &mut std::collections::BTreeSet<std::path::PathBuf>,
            ) {
                if let Ok(entries) = std::fs::read_dir(path) {
                    for entry in entries.flatten() {
                        let path = entry.path();
                        if path.is_dir() {
                            rollout_paths(&path, paths);
                        } else if path.extension().is_some_and(|ext| ext == "jsonl") {
                            paths.insert(path);
                        }
                    }
                }
            }
            let mut before = std::collections::BTreeSet::new();
            rollout_paths(&sessions, &mut before);
            let auth_path = sessions.join("auth.json");
            let auth_before = std::fs::read(&auth_path)
                .ok()
                .map(|bytes| blake3::hash(&bytes));
            let result =
                match super::extract(&path, "gpt-6.1-terra", "Return an empty memories array.") {
                    Ok(value) => value,
                    Err(error) => panic!("{}", error.message),
                };
            let body: serde_json::Value = serde_json::from_str(&result.content).unwrap();
            assert!(body["memories"].is_array());
            if let Some(usage) = &result.usage {
                eprintln!(
                    "input tokens: {}; output tokens: {}",
                    usage.input_tokens, usage.output_tokens
                );
            } else {
                eprintln!("usage unknown");
            }
            let mut after = std::collections::BTreeSet::new();
            rollout_paths(&sessions, &mut after);
            let added: Vec<_> = after.difference(&before).collect();
            let auth_unchanged = auth_before
                == std::fs::read(&auth_path)
                    .ok()
                    .map(|bytes| blake3::hash(&bytes));
            eprintln!(
                "ordinary session directory: {}; before: {}; after: {}; added: {}",
                sessions.display(),
                before.len(),
                after.len(),
                added.len()
            );
            if let Some(report_path) = std::env::var_os("KNOWTRACE_VERIFY_REPORT") {
                let report = serde_json::json!({"cliPath":info.path,"version":info.version,"model":"gpt-6.1-terra","output":body,"usageEvent":result.usage_event,"sessionsDirectory":sessions.display().to_string(),"beforeCount":before.len(),"afterCount":after.len(),"addedPaths":added.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),"authUnchanged":auth_unchanged});
                std::fs::write(report_path, serde_json::to_vec_pretty(&report).unwrap()).unwrap();
            }
            assert!(added.is_empty());
            assert!(auth_unchanged);
        }
    }
}
