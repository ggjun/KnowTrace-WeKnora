use serde::{Deserialize, Serialize};
use serde_json::{json, value::RawValue};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use toml_edit::{DocumentMut, InlineTable, Item, Table, Value};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Client {
    Codex,
    Minimax,
    Antigravity,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Target {
    client: Client,
    scope: String,
    project_path: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    path: String,
    server_name: String,
    snippet: String,
    action: &'static str,
    revision: String,
}

struct Edit {
    path: PathBuf,
    existing: Option<String>,
    updated: Option<String>,
    server_name: String,
    snippet: String,
}

impl Target {
    fn path(&self) -> Result<PathBuf, String> {
        let path = match (self.client, self.scope.as_str()) {
            (Client::Codex, "user") => std::env::var_os("CODEX_HOME")
                .filter(|directory| !directory.is_empty())
                .map(PathBuf::from)
                .or_else(|| dirs::home_dir().map(|p| p.join(".codex")))
                .ok_or("无法定位 Codex 配置目录")?
                .join("config.toml"),
            (Client::Antigravity, "user") => dirs::home_dir()
                .ok_or("无法定位 Antigravity 配置目录")?
                .join(".gemini/config/mcp_config.json"),
            (client, "project") => {
                let project = Path::new(self.project_path.trim());
                if !project.is_absolute() || !project.is_dir() {
                    return Err("请选择有效的项目目录".into());
                }
                let project = project.canonicalize().map_err(|e| e.to_string())?;
                match client {
                    Client::Codex => project.join(".codex").join("config.toml"),
                    Client::Minimax => project.join(".mcp.json"),
                    Client::Antigravity => project.join(".agents/mcp_config.json"),
                }
            }
            _ => return Err("此助手或作用域不支持写入 MCP 配置".into()),
        };
        let parent = path.parent().ok_or("配置路径无效")?;
        match parent.canonicalize() {
            Ok(directory) => Ok(directory.join(path.file_name().ok_or("配置文件名无效")?)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(path),
            Err(e) => Err(format!("无法检查配置目录：{e}")),
        }
    }
}

impl Edit {
    fn preview(&self) -> Preview {
        let path = self.path.display().to_string();
        let mut revision = blake3::Hasher::new();
        revision.update(path.as_bytes());
        for content in [&self.existing, &self.updated] {
            if let Some(content) = content {
                revision.update(&[1]);
                revision.update(blake3::hash(content.as_bytes()).as_bytes());
            } else {
                revision.update(&[0]);
            }
        }
        Preview {
            path,
            server_name: self.server_name.clone(),
            snippet: self.snippet.clone(),
            action: match (&self.existing, &self.updated) {
                (_, None) => "configured",
                (Some(_), Some(_)) => "append",
                (None, Some(_)) => "create",
            },
            revision: revision.finalize().to_hex().to_string(),
        }
    }
}

pub fn preview(target: &Target, endpoint: &str) -> Result<Preview, String> {
    Ok(build_edit(target, endpoint)?.preview())
}

pub fn apply(target: &Target, endpoint: &str, revision: &str) -> Result<Preview, String> {
    let edit = build_edit(target, endpoint)?;
    if edit.preview().revision != revision {
        return Err("配置已变化，请重新预览后再写入".into());
    }
    if let Some(updated) = &edit.updated {
        let directory = edit.path.parent().ok_or("配置路径无效")?;
        fs::create_dir_all(directory).map_err(|e| format!("无法创建配置目录：{e}"))?;
        let mut temporary =
            tempfile::NamedTempFile::new_in(directory).map_err(|e| e.to_string())?;
        temporary
            .write_all(updated.as_bytes())
            .map_err(|e| e.to_string())?;
        let (current, permissions) = read_config(&edit.path)?;
        if current != edit.existing {
            return Err("配置已变化，请重新预览后再写入".into());
        }
        if let Some(permissions) = permissions {
            temporary
                .as_file()
                .set_permissions(permissions)
                .map_err(|e| e.to_string())?;
        }
        temporary.as_file().sync_all().map_err(|e| e.to_string())?;
        let result = if edit.existing.is_some() {
            temporary.persist(&edit.path)
        } else {
            temporary.persist_noclobber(&edit.path)
        };
        result.map_err(|e| format!("无法写入 MCP 配置：{e}"))?;
    }
    preview(target, endpoint)
}

fn read_config(path: &Path) -> Result<(Option<String>, Option<fs::Permissions>), String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => fs::read_to_string(path)
            .map(|text| (Some(text), Some(metadata.permissions())))
            .map_err(|e| format!("无法读取 {}：{e}", path.display())),
        Ok(_) => Err(format!("{} 不是可直接写入的普通文件", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((None, None)),
        Err(e) => Err(format!("无法检查 {}：{e}", path.display())),
    }
}

fn build_edit(target: &Target, endpoint: &str) -> Result<Edit, String> {
    let path = target.path()?;
    let (existing, _) = read_config(&path)?;
    let source = existing.as_deref().unwrap_or_default();
    let (server_name, snippet, updated) = match target.client {
        Client::Codex => codex_edit(source, endpoint)?,
        Client::Minimax => json_edit(
            if existing.is_some() { source } else { "{}\n" },
            endpoint,
            false,
        )?,
        Client::Antigravity => json_edit(
            if existing.is_some() { source } else { "{}\n" },
            endpoint,
            true,
        )?,
    };
    Ok(Edit {
        path,
        existing,
        updated,
        server_name,
        snippet,
    })
}

fn available_name(occupied: impl Fn(&str) -> bool) -> String {
    if !occupied("knowtrace") {
        return "knowtrace".into();
    }
    (2..)
        .map(|n| format!("knowtrace-{n}"))
        .find(|name| !occupied(name))
        .unwrap()
}

fn codex_edit(source: &str, endpoint: &str) -> Result<(String, String, Option<String>), String> {
    let mut document = source
        .parse::<DocumentMut>()
        .map_err(|_| "现有 Codex 配置不是有效的 TOML")?;
    if !document.contains_key("mcp_servers") {
        let mut table = Table::new();
        table.set_implicit(true);
        document.insert("mcp_servers", Item::Table(table));
    }
    let servers = document["mcp_servers"]
        .as_table_like_mut()
        .ok_or("Codex 的 mcp_servers 必须是表")?;
    for (name, item) in servers.iter() {
        if let Some(entry) = item.as_table_like() {
            if entry.get("url").and_then(Item::as_str) == Some(endpoint)
                && entry.get("enabled").and_then(Item::as_bool) != Some(false)
                && !entry.contains_key("command")
            {
                return Ok((name.to_string(), String::new(), None));
            }
        }
    }
    let name = available_name(|candidate| servers.contains_key(candidate));
    let snippet = if let Some(servers) = document["mcp_servers"].as_inline_table_mut() {
        let mut inline = InlineTable::new();
        inline.insert("url", Value::from(endpoint));
        servers.insert(&name, Value::InlineTable(inline));
        format!("{name} = {{ url = \"{endpoint}\" }}")
    } else {
        let mut entry = Table::new();
        entry.insert("url", toml_edit::value(endpoint));
        document["mcp_servers"]
            .as_table_mut()
            .unwrap()
            .insert(&name, Item::Table(entry));
        format!("[mcp_servers.{name}]\nurl = \"{endpoint}\"")
    };
    let mut updated = document.to_string();
    if source.contains("\r\n") {
        updated = updated.replace("\r\n", "\n").replace('\n', "\r\n");
    }
    Ok((name, snippet, Some(updated)))
}

fn json_edit(
    source: &str,
    endpoint: &str,
    antigravity: bool,
) -> Result<(String, String, Option<String>), String> {
    type Object<'a> = BTreeMap<String, &'a RawValue>;
    let root: Object<'_> =
        serde_json::from_str(source).map_err(|_| "现有 MCP 配置不是有效的 JSON 对象")?;
    let server_source = root.get("mcpServers").map(|raw| raw.get());
    let servers: Object<'_> = match server_source {
        Some(text) => serde_json::from_str(text).map_err(|_| "mcpServers 必须是对象")?,
        None => BTreeMap::new(),
    };
    for (name, raw) in &servers {
        let entry: serde_json::Value =
            serde_json::from_str(raw.get()).map_err(|_| "MCP 服务器配置无效")?;
        let matches = if antigravity {
            entry["serverUrl"]
                .as_str()
                .or_else(|| entry["url"].as_str())
                == Some(endpoint)
                && entry["command"].is_null()
                && entry["disabled"].as_bool() != Some(true)
        } else {
            entry["url"].as_str() == Some(endpoint) && entry["type"].as_str() == Some("http")
        };
        if matches && entry["enabled"].as_bool() != Some(false) {
            return Ok((name.clone(), String::new(), None));
        }
    }
    let name = available_name(|candidate| servers.contains_key(candidate));
    let entry = if antigravity {
        format!(
            "\"{name}\": {{\n      \"serverUrl\": {}\n    }}",
            json!(endpoint)
        )
    } else {
        format!(
            "\"{name}\": {{\n      \"type\": \"http\",\n      \"url\": {}\n    }}",
            json!(endpoint)
        )
    };
    let member = format!("\"mcpServers\": {{\n    {entry}\n  }}");
    let snippet = format!("{{\n  {member}\n}}");
    let (object, populated, field, indent) = match server_source {
        Some(text) => (text, !servers.is_empty(), entry.as_str(), "  "),
        None => (source.trim(), !root.is_empty(), member.as_str(), ""),
    };
    // The borrowed JSON object is a slice of source. Insert before trailing whitespace so other members keep their bytes.
    let start = object.as_ptr() as usize - source.as_ptr() as usize;
    let end = object.len() - 1;
    let offset = object[..end].trim_end().len();
    let comma = if populated { "," } else { "" };
    let line_end = if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let close = if object[offset..end].contains('\n') {
        String::new()
    } else {
        format!("{line_end}{indent}")
    };
    let inserted = format!("{comma}\n{indent}  {field}").replace('\n', line_end);
    let index = start + offset;
    let updated = format!("{}{inserted}{close}{}", &source[..index], &source[index..]);
    Ok((name, snippet, Some(updated)))
}
