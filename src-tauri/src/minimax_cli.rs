use crate::{
    codex_cli::{cli_search_directories, CliError, CliExtraction, CliInfo, CliTestResult},
    model_api::{unfenced_json, ApiUsage},
};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    env,
    io::{Seek, Write},
    path::{Path, PathBuf},
    process::Command,
};

fn command(path: &Path) -> Result<Command, String> {
    if !path.is_absolute() || !path.is_file() {
        return Err("请选择已安装的 MiniMax Code CLI 程序".into());
    }
    let directory = path.parent().ok_or("无法定位 CLI 目录")?;
    let mut program = if path.extension().is_some_and(|ext| ext == "js") {
        let mut node = Command::new("node");
        node.arg(path);
        node
    } else if cfg!(windows) && path.extension().is_some_and(|ext| ext == "cmd") {
        let npm = directory.join("node_modules/@minimax-ai/code/cli.js");
        let base = directory.parent().ok_or("无法定位 MiniMax Code 安装目录")?;
        if npm.is_file() {
            let mut node = Command::new("node.exe");
            node.arg(npm);
            node
        } else {
            let release = std::fs::read_to_string(base.join("current"))
                .map_err(|_| "无法解析 mcode.cmd，请选择 MiniMax Code 的 cli.js 程序")?;
            let release = release.trim();
            if release.is_empty()
                || !release
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-._".contains(c))
                || matches!(release, "." | "..")
            {
                return Err("MiniMax Code 安装版本路径无效".into());
            }
            let launcher = base
                .join("releases")
                .join(release)
                .join(".mcode-launcher.cmd");
            Command::new(launcher)
        }
    } else {
        Command::new(path)
    };
    let paths = env::var_os("PATH").unwrap_or_default();
    let extras = [
        directory.to_path_buf(),
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ];
    let paths = env::join_paths(extras.into_iter().chain(env::split_paths(&paths)))
        .map_err(|e| e.to_string())?;
    program.env("PATH", paths);
    Ok(program)
}

pub fn inspect(path: &str) -> Result<CliInfo, String> {
    let executable = Path::new(path);
    let version_output = command(executable)?
        .arg("--version")
        .output()
        .map_err(|e| e.to_string())?;
    let version = String::from_utf8_lossy(&version_output.stdout)
        .trim()
        .to_string();
    let supported =
        semver::Version::parse(&version).is_ok_and(|v| (v.major, v.minor, v.patch) >= (0, 6, 3));
    if !version_output.status.success() || !supported {
        return Err("需要 MiniMax Code CLI 0.6.3 或更新版本".into());
    }
    let help = command(executable)?
        .args(["exec", "--help"])
        .output()
        .map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&help.stdout);
    if !help.status.success()
        || !["lightweight", "--input-format", "--output-format"]
            .iter()
            .all(|flag| text.contains(flag))
    {
        return Err("所选程序不支持 MiniMax Code CLI 的归档命令".into());
    }
    Ok(CliInfo {
        path: path.into(),
        version: format!("mcode {version}"),
        login_status: "使用 MiniMax Code CLI 的当前账号或自定义服务".into(),
    })
}

pub fn scan() -> Vec<CliInfo> {
    let mut directories = cli_search_directories();
    if let Some(home) = dirs::home_dir() {
        directories.push(home.join(".minimax-code/bin"));
    }
    let names: &[&str] = if cfg!(windows) {
        &["mcode.exe", "mcode.cmd"]
    } else {
        &["mcode"]
    };
    let mut seen = HashSet::new();
    directories
        .into_iter()
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .filter(|path| path.is_file())
        .filter(|path| path.canonicalize().is_ok_and(|path| seen.insert(path)))
        .filter_map(|path| inspect(path.to_str()?).ok())
        .collect()
}

pub fn models(path: &str) -> Result<Vec<String>, String> {
    let report = command(Path::new(path))?
        .args(["provider", "list", "--json"])
        .output()
        .map_err(|e| e.to_string())?;
    if !report.status.success() {
        return Err("无法读取 MiniMax Code CLI 模型，请在终端检查 mcode provider list".into());
    }
    let report: Value =
        serde_json::from_slice(&report.stdout).map_err(|_| "MiniMax Code CLI 模型列表格式无效")?;
    let providers = report
        .as_array()
        .or_else(|| report["providers"].as_array())
        .ok_or("MiniMax Code CLI 没有返回服务列表")?;
    let mut ids = Vec::new();
    for provider in providers {
        let Some(prefix) = provider["providerId"].as_str() else {
            continue;
        };
        if let Some(models) = provider["models"].as_array() {
            ids.extend(
                models
                    .iter()
                    .filter_map(|model| model["modelId"].as_str().or_else(|| model["id"].as_str()))
                    .map(|model| format!("{prefix}/{model}")),
            );
        }
    }
    ids.sort();
    ids.dedup();
    Ok(ids)
}

pub fn extract(path: &str, model: &str, prompt: &str) -> Result<CliExtraction, CliError> {
    let temp = tempfile::Builder::new()
        .prefix("knowtrace-minimax-")
        .tempdir()
        .map_err(|e| e.to_string())?;
    let mut input = tempfile::tempfile_in(temp.path()).map_err(|e| e.to_string())?;
    input
        .write_all(json!({"prompt": prompt}).to_string().as_bytes())
        .and_then(|_| input.rewind())
        .map_err(|e| e.to_string())?;
    let mut process = command(Path::new(path))?;
    process
        .current_dir(temp.path())
        .args([
            "exec",
            "--mode",
            "lightweight",
            "--timeout",
            "90s",
            "--output-format",
            "json",
            "--input",
            "-",
            "--input-format",
            "json",
        ])
        .stdin(input);
    let model = model.trim();
    if !model.is_empty() {
        if cfg!(windows)
            && process.get_program().to_string_lossy().ends_with(".cmd")
            && !model
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-._/+@:".contains(c))
        {
            return Err("MiniMax Code 模型 ID 含有 Windows 启动脚本不支持的字符"
                .to_string()
                .into());
        }
        process.args(["--model", model]);
    }
    let output = process.output().map_err(|e| e.to_string())?;
    let result: Value = serde_json::from_slice(&output.stdout).map_err(|_| {
        if output.status.success() {
            "MiniMax Code CLI 未返回可读的归档结果".to_string()
        } else {
            format!(
                "MiniMax Code CLI 运行失败（{}），请检查安装、登录与当前模型",
                output.status
            )
        }
    })?;
    let usage = result["usage"]["inputTokens"]
        .as_u64()
        .zip(result["usage"]["outputTokens"].as_u64())
        .map(|(input_tokens, output_tokens)| ApiUsage {
            input_tokens,
            output_tokens,
            reported: true,
        });
    if !output.status.success() || result["status"] != "succeeded" {
        let detail: String = result["error"]["message"]
            .as_str()
            .unwrap_or("请检查登录与当前模型")
            .chars()
            .take(240)
            .collect();
        return Err(CliError {
            message: format!("MiniMax Code CLI 归档失败：{detail}"),
            usage,
        });
    }
    let content = result["output"]
        .as_str()
        .map(|value| unfenced_json(value).into())
        .or_else(|| {
            result["output"]
                .is_object()
                .then(|| result["output"].to_string())
        })
        .ok_or_else(|| CliError {
            message: "MiniMax Code CLI 未返回文本".into(),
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn calls_mcode_in_lightweight_mode_and_reads_its_result() {
        let root = tempfile::tempdir().unwrap();
        let executable = root.path().join("mcode");
        std::fs::write(&executable, r#"#!/usr/bin/env python3
import json, sys
args = sys.argv[1:]
if args == ['--version']:
    print('0.6.9')
elif args == ['exec', '--help']:
    print('lightweight --input-format --output-format')
elif args == ['provider', 'list', '--json']:
    print(json.dumps({'providers': [{'providerId': 'minimax_oauth', 'models': [{'modelId': 'MiniMax-M4'}]}]}))
else:
    assert args == ['exec', '--mode', 'lightweight', '--timeout', '90s', '--output-format', 'json', '--input', '-', '--input-format', 'json', '--model', 'minimax_oauth/MiniMax-M4']
    assert json.load(sys.stdin) == {'prompt': '归档材料'}
    print(json.dumps({'type':'exec.result','status':'succeeded','output':'{"memories":[]}', 'usage':{'inputTokens':25,'outputTokens':7}}))
"#).unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
        let executable = executable.to_str().unwrap();
        assert_eq!(inspect(executable).unwrap().version, "mcode 0.6.9");
        assert_eq!(models(executable).unwrap(), ["minimax_oauth/MiniMax-M4"]);
        let result = extract(executable, "minimax_oauth/MiniMax-M4", "归档材料")
            .unwrap_or_else(|e| panic!("{}", e.message));
        assert_eq!(result.content, "{\"memories\":[]}");
        assert_eq!(result.usage.unwrap().output_tokens, 7);
    }
}
