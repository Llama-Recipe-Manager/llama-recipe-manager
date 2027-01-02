//! `.ini` presets: recipes serialised as llama-server `--models-preset` configuration.
//!
//! Keys within a preset section correspond to llama-server arguments without leading dashes.
//! Boolean flags default to `true`.

use std::collections::HashMap;
use std::fmt::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::db::Recipe;
use crate::process::expand_tilde_pub;

pub const EXTENSION: &str = "ini";

const FORBIDDEN_INI_FLAGS: &[&str] = &[
    "port",
    "p",
    "host",
    "m",
    "model",
    "model-path",
    "mmproj",
    "mm",
    "mmproj-url",
    "mmu",
    "log-file",
    "api-key",
    "api-key-file",
    "ssl-cert-file",
    "ssl-key-file",
    "hf-token",
    "hft",
    "api-prefix",
    "timeout",
    "to",
    "log-verbosity",
    "lv",
    "webui",
    "no-webui",
    "metrics",
    "slots",
    "no-slots",
];

const SHORT_FLAGS: &[&str] = &["c", "t", "b", "n", "ngl", "np"];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParsedIniPreset {
    pub name: String,
    pub description: String,
    pub model_path: String,
    pub mmproj_path: String,
    pub command: String,
    pub gpu_info: String,
    pub tags: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParsedIniFile {
    pub presets: Vec<ParsedIniPreset>,
    pub root_variables: HashMap<String, String>,
}

/// Appends `.ini` if missing.
#[must_use]
pub fn with_ini_extension(path: &str) -> PathBuf {
    let path = Path::new(path);
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION))
    {
        path.to_path_buf()
    } else {
        let mut name = path.as_os_str().to_os_string();
        name.push(".");
        name.push(EXTENSION);
        PathBuf::from(name)
    }
}

/// Replaces all `{var_name}` occurrences in `val` with values from `sym_table`.
#[must_use]
pub fn expand_vars(val: &str, sym_table: &HashMap<String, String>) -> String {
    let mut result = String::with_capacity(val.len());
    let mut chars = val.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if c == '{' {
            if let Some(end_rel) = val[i + 1..].find('}') {
                let end = i + 1 + end_rel;
                let var_name = &val[i + 1..end];
                if let Some(replacement) = sym_table.get(var_name) {
                    result.push_str(replacement);
                } else {
                    result.push_str(&val[i..=end]);
                }
                while let Some(&(next_i, _)) = chars.peek() {
                    if next_i <= end {
                        chars.next();
                    } else {
                        break;
                    }
                }
                continue;
            }
        }
        result.push(c);
    }
    result
}

#[derive(Debug)]
struct RawSection {
    name: String,
    comments: String,
    tags_meta: Option<String>,
    gpu_meta: Option<String>,
    pairs: Vec<(String, String)>,
}

#[must_use]
fn is_variable_key(key: &str) -> bool {
    key == "llama-root"
        || key == "llama-cpp-root"
        || key.ends_with("-root")
        || key.ends_with("-dir")
        || key.ends_with("-path")
}

#[must_use]
fn extract_placeholder_names(val: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut i = 0;
    while let Some(start) = val[i..].find('{') {
        let abs_start = i + start;
        if let Some(end) = val[abs_start + 1..].find('}') {
            let abs_end = abs_start + 1 + end;
            let name = &val[abs_start + 1..abs_end];
            if !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
            {
                names.push(name.to_string());
            }
            i = abs_end + 1;
        } else {
            break;
        }
    }
    names
}

#[must_use]
fn maybe_quote(val: &str) -> String {
    if val.contains(' ') || val.contains('"') || val.contains('\'') {
        shell_words::quote(val).to_string()
    } else {
        val.to_string()
    }
}

/// Parses an INI string containing llama-server model presets.
///
/// Expands `{var}` placeholders using discovered variables, section overrides,
/// and optional user-supplied `remaps`.
pub fn parse_ini_presets(content: &str, remaps: &HashMap<String, String>) -> ParsedIniFile {
    let mut sections: Vec<RawSection> = Vec::new();
    let mut current_section: Option<RawSection> = None;
    let mut accumulated_comments: Vec<String> = Vec::new();

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with(';') || trimmed.starts_with('#') {
            let comment_text = trimmed.trim_start_matches([';', '#', ' ']);
            if let Some(ref mut sec) = current_section {
                if let Some(desc) = comment_text.strip_prefix("description:") {
                    sec.comments = desc.trim().to_string();
                    continue;
                }
                if let Some(tags) = comment_text.strip_prefix("tags:") {
                    sec.tags_meta = Some(tags.trim().to_string());
                    continue;
                }
                if let Some(gpu) = comment_text.strip_prefix("gpu:") {
                    sec.gpu_meta = Some(gpu.trim().to_string());
                    continue;
                }
            }
            accumulated_comments.push(comment_text.to_string());
            continue;
        }

        if let Some(after_open) = trimmed.strip_prefix('[') {
            if let Some((raw_sec, after_close)) = after_open.split_once(']') {
                let trailing = after_close.trim();
                if trailing.is_empty() || trailing.starts_with(';') || trailing.starts_with('#') {
                    let sec_name = raw_sec.trim();
                    if !sec_name.is_empty() {
                        if let Some(prev) = current_section.take() {
                            sections.push(prev);
                        }
                        current_section = Some(RawSection {
                            name: sec_name.to_string(),
                            comments: accumulated_comments.join("\n"),
                            tags_meta: None,
                            gpu_meta: None,
                            pairs: Vec::new(),
                        });
                        accumulated_comments.clear();
                        continue;
                    }
                }
            }
        }

        if let Some((k, v)) = trimmed.split_once('=') {
            let key = k.trim();
            let val = v.split([';', '#']).next().unwrap_or("").trim();
            if !key.is_empty() {
                if let Some(ref mut sec) = current_section {
                    sec.pairs.push((key.to_string(), val.to_string()));
                }
            }
        }
    }

    if let Some(prev) = current_section {
        sections.push(prev);
    }

    // Discover root variables from [*] and other sections
    let mut global_pairs: Vec<(String, String)> = Vec::new();
    let mut root_vars: HashMap<String, String> = HashMap::new();

    for sec in &sections {
        if sec.name == "*" {
            for (k, v) in &sec.pairs {
                global_pairs.push((k.clone(), v.clone()));
                if is_variable_key(k) {
                    root_vars.insert(k.clone(), v.clone());
                }
            }
        } else {
            for (k, v) in &sec.pairs {
                if is_variable_key(k) {
                    root_vars.insert(k.clone(), v.clone());
                }
            }
        }
    }

    // Scan for any additional {var} references
    for sec in &sections {
        for (_, v) in &sec.pairs {
            for var_name in extract_placeholder_names(v) {
                root_vars.entry(var_name).or_default();
            }
        }
    }

    // Build preset list
    let mut presets = Vec::new();

    for sec in &sections {
        if sec.name == "*" {
            continue;
        }

        // Merge global defaults with section pairs
        let mut sec_dict: HashMap<String, String> = HashMap::new();
        let mut key_order: Vec<String> = Vec::new();

        for (k, v) in &global_pairs {
            if !sec_dict.contains_key(k) {
                key_order.push(k.clone());
            }
            sec_dict.insert(k.clone(), v.clone());
        }

        for (k, v) in &sec.pairs {
            if !sec_dict.contains_key(k) {
                key_order.push(k.clone());
            }
            sec_dict.insert(k.clone(), v.clone());
        }

        // Build symbol table for this section
        let mut sym_table = root_vars.clone();
        for (k, v) in &sec_dict {
            if is_variable_key(k) || root_vars.contains_key(k) {
                sym_table.insert(k.clone(), v.clone());
            }
        }
        for (k, v) in remaps {
            if !v.is_empty() {
                sym_table.insert(k.clone(), v.clone());
            }
        }

        // Extract model path
        let Some(raw_model) = sec_dict.get("model") else {
            continue;
        };
        let model_path = expand_vars(raw_model, &sym_table);
        if model_path.is_empty() {
            continue;
        }

        let mmproj_path = sec_dict
            .get("mmproj")
            .map(|raw| expand_vars(raw, &sym_table))
            .unwrap_or_default();

        let mut cmd_parts: Vec<String> = Vec::new();
        let mut tags_list: Vec<String> = Vec::new();

        if let Some(ref existing_tags) = sec.tags_meta {
            if !existing_tags.is_empty() {
                tags_list.push(existing_tags.clone());
            }
        }
        if let Some(runner) = sec_dict.get("runner") {
            tags_list.push(format!("runner:{runner}"));
        }

        for k in &key_order {
            if k == "model" || k == "mmproj" || k == "alias" || k == "runner" {
                continue;
            }
            if is_variable_key(k) || root_vars.contains_key(k) {
                continue;
            }
            if FORBIDDEN_INI_FLAGS.contains(&k.as_str()) {
                continue;
            }

            let Some(raw_v) = sec_dict.get(k) else {
                continue;
            };
            let v = expand_vars(raw_v, &sym_table);

            if k == "spec-draft-model" {
                cmd_parts.push("--model-draft".to_string());
                cmd_parts.push(maybe_quote(&v));
                continue;
            }

            if v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("on") {
                if k == "flash-attn" || k == "fit" || k == "cnv" || k == "reasoning-preserve" {
                    cmd_parts.push(format!("--{k} {}", v.to_ascii_lowercase()));
                } else {
                    cmd_parts.push(format!("--{k}"));
                }
            } else if v.eq_ignore_ascii_case("false") || v.eq_ignore_ascii_case("off") {
                if k != "mlock" {
                    cmd_parts.push(format!("--no-{k}"));
                }
            } else if SHORT_FLAGS.contains(&k.as_str()) {
                cmd_parts.push(format!("-{k} {}", maybe_quote(&v)));
            } else {
                cmd_parts.push(format!("--{k} {}", maybe_quote(&v)));
            }
        }

        let command = cmd_parts.join(" ");

        presets.push(ParsedIniPreset {
            name: sec.name.clone(),
            description: sec.comments.clone(),
            model_path,
            mmproj_path,
            command,
            gpu_info: sec.gpu_meta.clone().unwrap_or_default(),
            tags: tags_list.join(", "),
        });
    }

    ParsedIniFile {
        presets,
        root_variables: root_vars,
    }
}

/// Converts a single recipe into a llama-server preset INI section.
pub fn to_ini(recipe: &Recipe) -> Result<String, String> {
    let mut out = String::new();
    out.push_str("; Auto-generated llama.cpp model configuration preset\n");
    out.push_str("; Generated by Llama Recipe Manager\n");
    out.push_str("; For usage with: llama-server --models-preset <file.ini>\n\n");
    format_recipe_section(&mut out, recipe)?;
    Ok(out)
}

/// Converts multiple recipes into a unified llama-server models preset INI file.
pub fn all_to_ini(recipes: &[Recipe]) -> Result<String, String> {
    let mut out = String::new();
    out.push_str("; Auto-generated llama.cpp models configuration file\n");
    out.push_str("; Exported from Llama Recipe Manager\n");
    out.push_str("; For usage with: llama-server --models-preset <file.ini>\n\n");

    for (i, recipe) in recipes.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        format_recipe_section(&mut out, recipe)?;
    }

    Ok(out)
}

fn format_recipe_section(out: &mut String, recipe: &Recipe) -> Result<(), String> {
    let model_path = validate_ini_path(&recipe.name, "model", &recipe.model_path)?;
    if model_path.is_empty() {
        return Err(format!(
            "Cannot export recipe '{}' to INI: model path is empty",
            recipe.name
        ));
    }

    let mmproj_path = if recipe.mmproj_path.is_empty() {
        None
    } else {
        Some(validate_ini_path(
            &recipe.name,
            "mmproj",
            &recipe.mmproj_path,
        )?)
    };

    let tokens = shell_words::split(&recipe.command)
        .map_err(|e| format!("Failed to parse command for recipe '{}': {e}", recipe.name))?;

    let args: &[String] = if !tokens.is_empty()
        && (tokens[0] == "llama-server" || tokens[0].ends_with("/llama-server"))
    {
        &tokens[1..]
    } else {
        &tokens
    };

    let mut entries: Vec<(String, String)> = Vec::new();
    let mut explicit_alias: Option<String> = None;
    let mut i = 0;

    while i < args.len() {
        let arg = &args[i];

        if is_value_token(arg) {
            i += 1;
            continue;
        }

        if let Some(rest) = arg.strip_prefix("--").or_else(|| arg.strip_prefix('-')) {
            if rest.is_empty() {
                i += 1;
                continue;
            }

            if let Some((key, raw_val)) = rest.split_once('=') {
                if key.is_empty() {
                    i += 1;
                    continue;
                }
                validate_ini_key(&recipe.name, key)?;

                if key != "m" && key != "model" && key != "mmproj" {
                    let val = format_ini_value(&recipe.name, key, raw_val)?;
                    if key == "a" || key == "alias" {
                        explicit_alias = Some(val.clone());
                        entries.push(("alias".to_string(), val));
                    } else {
                        entries.push((key.to_string(), val));
                    }
                }
                i += 1;
            } else {
                let key = rest;
                validate_ini_key(&recipe.name, key)?;

                if key == "m" || key == "model" || key == "mmproj" {
                    if i + 1 < args.len() && is_value_token(&args[i + 1]) {
                        i += 2;
                    } else {
                        i += 1;
                    }
                } else if i + 1 < args.len() && is_value_token(&args[i + 1]) {
                    let val = format_ini_value(&recipe.name, key, &args[i + 1])?;
                    if key == "a" || key == "alias" {
                        explicit_alias = Some(val.clone());
                        entries.push(("alias".to_string(), val));
                    } else {
                        entries.push((key.to_string(), val));
                    }
                    i += 2;
                } else {
                    entries.push((key.to_string(), "true".to_string()));
                    i += 1;
                }
            }
        } else {
            i += 1;
        }
    }

    let section_source = explicit_alias.as_deref().unwrap_or(&recipe.name);
    let section_name = sanitize_section_name(section_source, &recipe.name)?;

    let _ = writeln!(out, "[{section_name}]");
    let _ = writeln!(out, "model = {model_path}");

    if let Some(mmproj) = mmproj_path {
        let _ = writeln!(out, "mmproj = {mmproj}");
    }

    if !recipe.description.is_empty() {
        let _ = writeln!(
            out,
            "; description: {}",
            flatten_newlines(&recipe.description)
        );
    }
    if !recipe.tags.is_empty() {
        let _ = writeln!(out, "; tags: {}", flatten_newlines(&recipe.tags));
    }
    if !recipe.gpu_info.is_empty() {
        let _ = writeln!(out, "; gpu: {}", flatten_newlines(&recipe.gpu_info));
    }

    for (key, val) in &entries {
        let _ = writeln!(out, "{key} = {val}");
    }

    if explicit_alias.is_none() && !contains_comment_delimiter(&section_name) {
        let _ = writeln!(out, "alias = {section_name}");
    }

    Ok(())
}

fn sanitize_section_name(raw: &str, recipe_name: &str) -> Result<String, String> {
    let flattened = flatten_newlines(raw);
    let stripped: String = flattened
        .chars()
        .filter(|&c| c != '[' && c != ']')
        .collect();
    let trimmed = stripped.trim();

    if trimmed.is_empty() || trimmed == "*" {
        return Err(format!(
            "Cannot export recipe '{recipe_name}' to INI: section name is empty or reserved"
        ));
    }

    Ok(trimmed.to_string())
}

fn validate_ini_key(recipe_name: &str, key: &str) -> Result<(), String> {
    if key.starts_with('-')
        || key
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '=' | ';' | '#' | '[' | ']'))
    {
        return Err(format!(
            "Cannot export recipe '{recipe_name}' to INI: invalid option name '{key}'"
        ));
    }
    Ok(())
}

fn validate_ini_path(recipe_name: &str, field: &str, raw_path: &str) -> Result<String, String> {
    if raw_path.contains('\r') || raw_path.contains('\n') {
        return Err(format!(
            "Cannot export recipe '{recipe_name}' to INI: {field} path contains a newline"
        ));
    }
    let expanded = expand_tilde_pub(raw_path);
    reject_comment_delimiters(recipe_name, field, &expanded)?;
    Ok(expanded)
}

fn format_ini_value(recipe_name: &str, key: &str, raw_val: &str) -> Result<String, String> {
    let expanded = expand_tilde_pub(raw_val);
    let flattened = flatten_newlines(&expanded);
    reject_comment_delimiters(recipe_name, key, &flattened)?;
    Ok(flattened)
}

fn reject_comment_delimiters(recipe_name: &str, key: &str, val: &str) -> Result<(), String> {
    if let Some(ch) = val.chars().find(|&c| c == ';' || c == '#') {
        return Err(format!(
            "Cannot export recipe '{recipe_name}' to INI: value for '{key}' contains '{ch}', which llama-server treats as a comment delimiter"
        ));
    }
    Ok(())
}

fn contains_comment_delimiter(s: &str) -> bool {
    s.contains(';') || s.contains('#')
}

fn flatten_newlines(s: &str) -> String {
    s.replace("\r\n", " ").replace(['\r', '\n'], " ")
}

fn is_value_token(token: &str) -> bool {
    if !token.starts_with('-') {
        return true;
    }
    // Negative numbers like -1 or -0.5 are values, not flag options
    let after_minus = &token[1..];
    after_minus
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_recipe() -> Recipe {
        Recipe {
            id: "test-id".to_string(),
            name: "Gemma 4 12B".to_string(),
            description: "Fast reasoning model".to_string(),
            command: "--ctx-size 16384 -ngl 99 --temp 0.7 --top-k 50 --jinja --chat-template-kwargs '{\"enable_thinking\":true}'".to_string(),
            model_path: "/models/gemma-4-12b.gguf".to_string(),
            mmproj_path: "/models/mmproj.gguf".to_string(),
            gpu_info: "RTX 4090".to_string(),
            tags: "gemma, 12b".to_string(),
            created_at: String::new(),
            updated_at: String::new(),
            pinned: false,
            last_used_at: String::new(),
        }
    }

    #[test]
    fn with_ini_extension_appends_when_missing_and_preserves_existing() {
        assert_eq!(with_ini_extension("presets"), PathBuf::from("presets.ini"));
        assert_eq!(
            with_ini_extension("presets.ini"),
            PathBuf::from("presets.ini")
        );
        assert_eq!(
            with_ini_extension("presets.INI"),
            PathBuf::from("presets.INI")
        );
        assert_eq!(
            with_ini_extension("/tmp/my.model"),
            PathBuf::from("/tmp/my.model.ini")
        );
    }

    #[test]
    fn formats_single_recipe_ini() {
        let text = to_ini(&sample_recipe()).unwrap();
        assert!(text.contains("[Gemma 4 12B]"));
        assert!(text.contains("model = /models/gemma-4-12b.gguf"));
        assert!(text.contains("mmproj = /models/mmproj.gguf"));
        assert!(text.contains("ctx-size = 16384"));
        assert!(text.contains("ngl = 99"));
        assert!(text.contains("temp = 0.7"));
        assert!(text.contains("top-k = 50"));
        assert!(text.contains("jinja = true"));
        assert!(text.contains("chat-template-kwargs = {\"enable_thinking\":true}"));
        assert!(text.contains("alias = Gemma 4 12B"));
        assert!(text.contains("; description: Fast reasoning model"));
    }

    #[test]
    fn formats_all_recipes_ini_without_global_defaults() {
        let mut second = sample_recipe();
        second.name = "Qwen3 8B".to_string();
        second.command = "-c 8192".to_string();
        let text = all_to_ini(&[sample_recipe(), second]).unwrap();
        assert!(!text.contains("[*]"));
        assert!(!text.contains("flash-attn"));
        assert!(text.contains("[Gemma 4 12B]"));
        assert!(text.contains("[Qwen3 8B]"));
    }

    #[test]
    fn handles_explicit_alias_and_negative_numbers() {
        let mut r = sample_recipe();
        r.command = "-a custom-alias -ngl -1".to_string();
        let text = to_ini(&r).unwrap();
        assert!(text.contains("[custom-alias]"));
        assert!(text.contains("alias = custom-alias"));
        assert!(text.contains("ngl = -1"));
    }

    #[test]
    fn handles_equals_form_and_skips_model_and_mmproj_flags() {
        let mut r = sample_recipe();
        r.command = "--ctx-size=8192 -c=4096 --model=/ignored.gguf -m /ignored2.gguf --mmproj=/ignored-mm.gguf --mmproj /ignored-mm2.gguf --alias=eq-alias".to_string();
        let text = to_ini(&r).unwrap();
        assert!(text.contains("[eq-alias]"));
        assert!(text.contains("alias = eq-alias"));
        assert!(text.contains("ctx-size = 8192"));
        assert!(text.contains("c = 4096"));
        assert!(!text.contains("ignored"));
    }

    #[test]
    fn rejects_values_containing_semicolon_or_hash() {
        let mut r = sample_recipe();
        r.command = "--samplers penalties;dry;top_k".to_string();
        let err = to_ini(&r).unwrap_err();
        assert!(err.contains("samplers"));
        assert!(err.contains(';'));

        r.command = "--samplers=penalties;dry".to_string();
        assert!(to_ini(&r).is_err());

        r.command = "--prompt 'hello #world'".to_string();
        let err = to_ini(&r).unwrap_err();
        assert!(err.contains("prompt"));
        assert!(err.contains('#'));

        r.command = "--ctx-size 4096".to_string();
        r.model_path = "/models/c#/model.gguf".to_string();
        assert!(to_ini(&r).is_err());
    }

    #[test]
    fn flattens_multiline_values_and_sanitizes_section_brackets() {
        let mut r = sample_recipe();
        r.name = "Qwen3 [32B] fast".to_string();
        r.command = "--chat-template-kwargs '{\n  \"enable_thinking\": true\n}'".to_string();
        let text = to_ini(&r).unwrap();
        assert!(text.contains("[Qwen3 32B fast]"));
        assert!(text.contains("chat-template-kwargs = {   \"enable_thinking\": true }"));

        r.name = "[]".to_string();
        assert!(to_ini(&r).is_err());
    }

    #[test]
    fn ignores_lone_dash_and_double_dash_tokens() {
        let mut r = sample_recipe();
        r.command = "--ctx-size 4096 - -- --jinja".to_string();
        let text = to_ini(&r).unwrap();
        assert!(text.contains("ctx-size = 4096"));
        assert!(text.contains("jinja = true"));
        assert!(!text.contains("\n ="));
        assert!(!text.contains("\n="));
    }

    #[test]
    fn expands_tilde_in_paths() {
        let Ok(home) = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")) else {
            return;
        };
        let mut r = sample_recipe();
        r.model_path = "~/Models/gemma.gguf".to_string();
        r.mmproj_path = "~/Models/mmproj.gguf".to_string();
        r.command = "--lora ~/Models/adapter.gguf".to_string();
        let text = to_ini(&r).unwrap();
        assert!(text.contains(&format!("model = {home}/Models/gemma.gguf")));
        assert!(text.contains(&format!("mmproj = {home}/Models/mmproj.gguf")));
        assert!(text.contains(&format!("lora = {home}/Models/adapter.gguf")));
    }

    #[test]
    fn parses_ini_with_root_expansion_global_defaults_and_inline_comments() {
        let ini = r"
[*]
llama-root = /opt/models ; base directory
ngl = 999 # offload all layers
flash-attn = on
port = 8080

; Top-level description
[gemma4] ; trailing section comment
model = {llama-root}/gemma-4-12b.gguf ; primary model
mmproj = {llama-root}/mmproj.gguf
c = 65536 # max context
";
        let remaps = HashMap::new();
        let parsed = parse_ini_presets(ini, &remaps);
        assert_eq!(parsed.presets.len(), 1);
        let p = &parsed.presets[0];
        assert_eq!(p.name, "gemma4");
        assert_eq!(p.model_path, "/opt/models/gemma-4-12b.gguf");
        assert_eq!(p.mmproj_path, "/opt/models/mmproj.gguf");
        assert_eq!(p.description, "Top-level description");
        assert!(p.command.contains("-ngl 999"));
        assert!(p.command.contains("-c 65536"));
        assert!(p.command.contains("--flash-attn on"));
        assert!(!p.command.contains("8080"));
    }

    #[test]
    fn handles_variable_remapping() {
        let ini = r"
[*]
llama-root = /home/user/models

[model1]
model = {llama-root}/test.gguf
";
        let mut remaps = HashMap::new();
        remaps.insert("llama-root".to_string(), "/media/ssd/models".to_string());
        let parsed = parse_ini_presets(ini, &remaps);
        assert_eq!(parsed.presets[0].model_path, "/media/ssd/models/test.gguf");
    }

    #[test]
    fn handles_spec_draft_model_and_comments() {
        let ini = r"
[*]
llama-root = /models

; High performance reasoning
; Fits in 16GB VRAM
[reasoning-model]
model = {llama-root}/base.gguf
spec-draft-model = {llama-root}/draft.gguf
spec-type = draft-mtp
temp = 1.0
runner = diffusion
";
        let remaps = HashMap::new();
        let parsed = parse_ini_presets(ini, &remaps);
        let p = &parsed.presets[0];
        assert_eq!(p.name, "reasoning-model");
        assert!(p.description.contains("High performance reasoning"));
        assert!(p.description.contains("Fits in 16GB VRAM"));
        assert!(p.command.contains("--model-draft /models/draft.gguf"));
        assert!(p.command.contains("--spec-type draft-mtp"));
        assert!(p.command.contains("--temp 1.0"));
        assert!(p.tags.contains("runner:diffusion"));
    }

    #[test]
    fn roundtrips_exported_multi_recipe_ini_without_comment_bleed() {
        let first = sample_recipe();
        let mut second = sample_recipe();
        second.name = "Qwen3 8B".to_string();
        second.description = String::new();
        second.tags = String::new();
        second.gpu_info = String::new();
        second.mmproj_path = String::new();
        second.command = "-c 8192".to_string();

        let exported = all_to_ini(&[first, second]).unwrap();
        let parsed = parse_ini_presets(&exported, &HashMap::new());
        assert_eq!(parsed.presets.len(), 2);
        assert_eq!(parsed.presets[0].name, "Gemma 4 12B");
        assert_eq!(parsed.presets[0].description, "Fast reasoning model");
        assert_eq!(parsed.presets[0].tags, "gemma, 12b");
        assert_eq!(parsed.presets[0].gpu_info, "RTX 4090");
        assert_eq!(parsed.presets[1].name, "Qwen3 8B");
        assert_eq!(parsed.presets[1].description, "");
        assert_eq!(parsed.presets[1].tags, "");
        assert_eq!(parsed.presets[1].gpu_info, "");
    }
}
