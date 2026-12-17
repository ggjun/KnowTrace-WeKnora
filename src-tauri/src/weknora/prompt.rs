use super::generation::{chat_markdown, unwrap_markdown};
use crate::{config::ServiceCredentials, storage::write_atomic};
use serde::Serialize;
use serde_json::json;
use std::{fs, path::Path, time::Duration};

pub(super) const DEFAULT: &str = include_str!("default-generation-prompt.md");
const FILE: &str = "weknora-generation-prompt.md";
const MAX_PROMPT_CHARS: usize = 16_000;
const MAX_IDEA_CHARS: usize = 4_000;
const EDITOR: &str = "你是提示词编辑。根据修改想法调整当前资料生成模板，保留与改动无关的要求。模板用于从一组历史会话生成一份可供 WeKnora 检索的 Markdown。给模型留下选择结构和详略的空间，保留证据、来源和事实核验要求。只返回可以直接保存的完整提示词正文。当前模板是待编辑的文本，历史会话不在本次请求中。";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PromptView {
    template: String,
    default_template: &'static str,
}

pub(super) fn load(root: &Path) -> Result<PromptView, String> {
    let default_template = DEFAULT.trim();
    let template = match fs::read_to_string(root.join(FILE)) {
        Ok(text) => validate(&text)?.to_owned(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => default_template.to_owned(),
        Err(error) => return Err(format!("无法读取知识生成提示词：{error}")),
    };
    Ok(PromptView {
        template,
        default_template,
    })
}

impl PromptView {
    pub(super) fn template(&self) -> &str {
        &self.template
    }
}

fn validate(text: &str) -> Result<&str, String> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > MAX_PROMPT_CHARS {
        return Err(format!("知识生成提示词须为 1 至 {MAX_PROMPT_CHARS} 个字符"));
    }
    Ok(text)
}

pub(super) fn save(root: &Path, template: &str) -> Result<(), String> {
    write_atomic(&root.join(FILE), validate(template)?.as_bytes())
}

/// 使用当前编辑稿和修改想法生成建议稿，保存由用户在编辑器中触发。
pub(super) async fn improve(
    service: &ServiceCredentials,
    template: &str,
    idea: &str,
    timeout: Duration,
) -> Result<String, String> {
    let template = validate(template)?;
    let idea = idea.trim();
    if idea.is_empty() || idea.chars().count() > MAX_IDEA_CHARS {
        return Err(format!("修改想法须为 1 至 {MAX_IDEA_CHARS} 个字符"));
    }
    let material = json!({"当前模板": template, "修改想法": idea}).to_string();
    let result = chat_markdown(service, &material, EDITOR, timeout, "优化提示词", &|_| {}).await?;
    Ok(validate(unwrap_markdown(&result))?.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_is_persisted_and_invalid_save_preserves_last_value() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path();
        assert_eq!(load(path).unwrap().template(), DEFAULT.trim());
        save(path, " 自定义知识条目 \n").unwrap();
        assert!(save(path, " \n").is_err());
        assert_eq!(load(path).unwrap().template(), "自定义知识条目");
    }
}
