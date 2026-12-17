use crate::{
    codex_cli::{cli_search_directories, CliError, CliExtraction, CliInfo, CliTestResult},
    model_api::{unfenced_json, ApiUsage},
};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    env, fs,
    io::{Seek, Write},
    path::{Path, PathBuf},
    process::Command,
};

pub fn settings_dir() -> Result<PathBuf, String> {
    env::var_os("GEMINI_CLI_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(dirs::home_dir)
        .map(|path| path.join(".gemini"))
        .ok_or_else(|| "无法定位 Gemini CLI 配置目录".into())
}

fn command(path: &Path) -> Result<Command, String> {
    if !path.is_absolute() || !path.is_file() {
        return Err("请选择已安装的 Gemini CLI 程序".into());
    }
    let directory = path.parent().ok_or("无法定位 CLI 目录")?;
    let mut program = if cfg!(windows) && path.extension().is_some_and(|ext| ext == "cmd") {
        let entry = directory.join("node_modules/@google/gemini-cli/bundle/gemini.js");
        if !entry.is_file() {
            return Err("无法解析 gemini.cmd，请选择 Gemini CLI 的 gemini.js".into());
        }
        let mut node = Command::new("node.exe");
        node.arg(entry);
        node
    } else if path.extension().is_some_and(|ext| ext == "js") {
        let mut node = Command::new("node");
        node.arg(path);
        node
    } else {
        Command::new(path)
    };
    let paths = env::var_os("PATH").unwrap_or_default();
    let extras = [
        directory.to_path_buf(),
        "/opt/homebrew/bin".into(),
        "/usr/local/bin".into(),
    ];
    program.env(
        "PATH",
        env::join_paths(extras.into_iter().chain(env::split_paths(&paths)))
            .map_err(|e| e.to_string())?,
    );
    Ok(program)
}

pub fn inspect(path: &str) -> Result<CliInfo, String> {
    let executable = Path::new(path);
    let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let output = command(executable)?
        .current_dir(temp.path())
        .env("GEMINI_CLI_HOME", temp.path())
        .arg("--version")
        .output()
        .map_err(|e| e.to_string())?;
    let version = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if !output.status.success() || semver::Version::parse(&version).is_err() {
        return Err("无法读取 Gemini CLI 版本".into());
    }
    let help = command(executable)?
        .current_dir(temp.path())
        .env("GEMINI_CLI_HOME", temp.path())
        .arg("--help")
        .output()
        .map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&help.stdout);
    if !help.status.success()
        || !["--output-format", "--approval-mode", "--model"]
            .iter()
            .all(|flag| text.contains(flag))
    {
        return Err("所选程序不支持 Gemini CLI 的非交互模式".into());
    }
    Ok(CliInfo {
        path: path.into(),
        version: format!("Gemini CLI {version}"),
        login_status: "使用 Gemini CLI 当前授权或环境变量".into(),
    })
}

pub fn scan() -> Vec<CliInfo> {
    let names: &[&str] = if cfg!(windows) {
        &["gemini.exe", "gemini.cmd"]
    } else {
        &["gemini"]
    };
    let mut seen = HashSet::new();
    cli_search_directories()
        .into_iter()
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .filter(|path| path.is_file())
        .filter(|path| {
            path.canonicalize()
                .is_ok_and(|canonical| seen.insert(canonical))
        })
        .filter_map(|path| inspect(path.to_str()?).ok())
        .collect()
}

pub fn models(path: &str) -> Result<Vec<String>, String> {
    let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let output = command(Path::new(path))?
        .current_dir(temp.path())
        .env("GEMINI_CLI_HOME", temp.path())
        .args(["models", "list", "--output-format", "json"])
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err("Gemini CLI 无法列出模型，可跟随默认配置或手动指定模型".into());
    }
    let items: Vec<Value> =
        serde_json::from_slice(&output.stdout).map_err(|_| "Gemini CLI 未返回 JSON 模型列表")?;
    Ok(items
        .iter()
        .filter_map(|item| item["modelId"].as_str().map(str::to_owned))
        .collect())
}

pub fn extract(path: &str, model: &str, prompt: &str) -> Result<CliExtraction, CliError> {
    let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let isolated = temp.path().join(".gemini");
    fs::create_dir(&isolated).map_err(|e| e.to_string())?;
    let user = settings_dir()?;
    let user_settings = match fs::read_to_string(user.join("settings.json")) {
        Ok(text) => serde_json::from_str::<Value>(&text).map_err(|e| e.to_string())?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Value::Null,
        Err(error) => return Err(error.to_string().into()),
    };
    for name in ["oauth_creds.json", "google_accounts.json"] {
        if user.join(name).is_file() {
            fs::copy(user.join(name), isolated.join(name)).map_err(|e| e.to_string())?;
        }
    }
    let settings = isolated.join("settings.json");
    let mut settings_data = json!({
        "tools": {"core": ["knowtrace_disabled"]},
        "mcp": {"allowed": []},
        "context": {"fileName": []},
        "general": {"enableAutoUpdate": false},
        "telemetry": {"enabled": false}
    });
    if let Some(selected) = user_settings["security"]["auth"]["selectedType"].as_str() {
        settings_data["security"]["auth"]["selectedType"] = json!(selected);
    }
    if let Some(model) = user_settings["model"]["name"].as_str() {
        settings_data["model"]["name"] = json!(model);
    }
    fs::write(&settings, settings_data.to_string()).map_err(|e| e.to_string())?;
    let mut input = tempfile::tempfile_in(temp.path()).map_err(|e| e.to_string())?;
    input
        .write_all(prompt.as_bytes())
        .and_then(|_| input.rewind())
        .map_err(|e| e.to_string())?;
    let mut process = command(Path::new(path))?;
    process
        .current_dir(temp.path())
        .env("GEMINI_CLI_HOME", temp.path())
        .env("GEMINI_CLI_TRUST_WORKSPACE", "true")
        .env("GEMINI_CLI_SYSTEM_SETTINGS_PATH", &settings)
        .env("GEMINI_CLI_SYSTEM_DEFAULTS_PATH", &settings)
        .args(["--output-format", "json", "--approval-mode", "plan"])
        .stdin(input);
    if !model.trim().is_empty() {
        process.args(["--model", model.trim()]);
    }
    let output = process.output().map_err(|e| e.to_string())?;
    let result: Value = serde_json::from_slice(&output.stdout).map_err(|_| {
        format!(
            "Gemini CLI 未返回 JSON（{}），请检查 CLI 安装与登录状态",
            output.status
        )
    })?;
    let totals = result["stats"]["models"].as_object();
    let usage = totals.filter(|models| !models.is_empty()).map(|models| {
        let (input_tokens, output_tokens) =
            models.values().fold((0, 0), |(input, output), model| {
                (
                    input + model["tokens"]["input"].as_u64().unwrap_or_default(),
                    output + model["tokens"]["candidates"].as_u64().unwrap_or_default(),
                )
            });
        ApiUsage {
            input_tokens,
            output_tokens,
            reported: true,
        }
    });
    if !output.status.success() || result["error"].is_object() {
        let detail: String = result["error"]["message"]
            .as_str()
            .unwrap_or("请检查登录与当前模型")
            .chars()
            .take(240)
            .collect();
        return Err(CliError {
            message: format!("Gemini CLI 归档失败：{detail}"),
            usage,
        });
    }
    let content = result["response"]
        .as_str()
        .map(|text| unfenced_json(text).into())
        .ok_or_else(|| CliError {
            message: "Gemini CLI 未返回文本".into(),
            usage: usage.clone(),
        })?;
    Ok(CliExtraction {
        content,
        usage,
        #[cfg(test)]
        usage_event: Some(result),
    })
}

pub fn test(path: &str, model: &str) -> CliTestResult {
    match extract(path, model, "只输出 JSON 对象：{\"memories\":[]}") {
        Ok(result) => {
            let success = serde_json::from_str::<Value>(&result.content)
                .is_ok_and(|value| value["memories"].is_array());
            let message = if success {
                "当前模型测试成功"
            } else {
                "CLI 未返回有效的 memories 数组"
            };
            CliTestResult {
                success,
                usage: result.usage,
                message: message.into(),
            }
        }
        Err(error) => CliTestResult {
            success: false,
            usage: error.usage,
            message: error.message,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires a separately installed official Gemini CLI and a configured Gemini endpoint"]
    fn official_gemini_cli_headless() {
        let path = env::var("KNOWTRACE_TEST_GEMINI").unwrap();
        assert!(inspect(&path).unwrap().version.starts_with("Gemini CLI "));
        assert!(!models(&path).unwrap().is_empty());
        let result = test(&path, &env::var("KNOWTRACE_TEST_GEMINI_MODEL").unwrap());
        assert!(result.success, "{}", result.message);
        assert!(result.usage.is_some_and(|usage| usage.reported));
    }
}
