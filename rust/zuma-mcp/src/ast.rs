use crate::OutlineEntry;
use serde::Serialize;
use serde_json::{Value, json};
use std::cmp;
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::process::Command;
use tree_sitter::{Node, Parser, Tree};

const MAX_FILE_BYTES: u64 = 50 * 1024 * 1024;

#[derive(Clone, Debug, Serialize)]
pub struct ExtractedSymbol {
    pub name: String,
    pub qualified_name: String,
    pub kind: SymbolKind,
    pub start_line: usize,
    pub end_line: usize,
    pub signature: String,
    pub title: String,
    pub body_hash: String,
    pub level: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct ReferencedName {
    pub name: String,
    pub line: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SymbolKind {
    Class,
    Struct,
    Interface,
    Record,
    Enum,
    Type,
    Namespace,
    Function,
    Method,
    Constructor,
    Property,
}

pub fn supports_extension(extension: &str) -> bool {
    matches!(
        extension.to_ascii_lowercase().as_str(),
        "cs" | "ts" | "mts" | "cts" | "tsx"
    )
}

pub fn outline(path: &Path, source: &str) -> Result<Vec<OutlineEntry>, String> {
    let symbols = extract(path, source)?;
    let total_lines = source.lines().count();
    let mut entries = symbols
        .into_iter()
        .map(|symbol| OutlineEntry {
            start: symbol.start_line,
            end: symbol.end_line,
            level: symbol.level,
            title: symbol.title,
        })
        .collect::<Vec<_>>();
    for index in 0..entries.len() {
        entries[index].end = entries[index + 1..]
            .iter()
            .find(|entry| entry.level <= entries[index].level)
            .map(|entry| entry.start.saturating_sub(1))
            .unwrap_or(total_lines)
            .max(entries[index].start);
    }
    Ok(entries)
}

pub fn read_symbol(arguments: &Value) -> Value {
    let Some(path_text) = arguments.get("path").and_then(Value::as_str) else {
        return json!({ "status": "error", "message": "path must be a string" });
    };
    let Some(requested) = arguments.get("symbol").and_then(Value::as_str) else {
        return json!({ "status": "error", "message": "symbol must be a string" });
    };
    if requested.trim().is_empty() || requested.chars().count() > 256 {
        return json!({ "status": "error", "message": "symbol must contain 1 to 256 characters." });
    }
    let path = Path::new(path_text);
    if !path.is_absolute() || !path.is_file() {
        return json!({ "status": "error", "message": crate::file_tools::path_problem(path, "file") });
    }
    let bytes = match fs::metadata(path) {
        Ok(metadata) => metadata.len(),
        Err(error) => return json!({ "status": "error", "message": error.to_string() }),
    };
    if bytes > MAX_FILE_BYTES {
        return json!({ "status": "error", "message": "File exceeds 50 MB limit." });
    }
    let source = match fs::read_to_string(path) {
        Ok(source) => source,
        Err(error) => return json!({ "status": "error", "message": error.to_string() }),
    };
    let symbols = match extract(path, &source) {
        Ok(symbols) => symbols,
        Err(error) => return json!({ "status": "error", "message": error }),
    };
    let matches = symbols
        .into_iter()
        .filter(|symbol| symbol.name.eq_ignore_ascii_case(requested.trim()))
        .collect::<Vec<_>>();
    if matches.is_empty() {
        return json!({
            "status": "error",
            "path": path_text,
            "message": "No declared symbol matched."
        });
    }
    let occurrence = arguments
        .get("occurrence")
        .and_then(Value::as_u64)
        .map(|value| value as usize);
    if matches.len() > 1 && occurrence.is_none() {
        return json!({
            "status": "ambiguous",
            "path": path_text,
            "symbol": requested,
            "matchCount": matches.len(),
            "matches": matches.iter().enumerate().map(|(index, symbol)| json!({
                "occurrence": index + 1,
                "start": symbol.start_line,
                "end": symbol.end_line,
                "title": symbol.title
            })).collect::<Vec<_>>()
        });
    }
    let selected_occurrence = occurrence.unwrap_or(1);
    if selected_occurrence < 1 || selected_occurrence > matches.len() {
        return json!({
            "status": "error",
            "path": path_text,
            "symbol": requested,
            "message": format!("occurrence must be between 1 and {}.", matches.len())
        });
    }
    let selected = &matches[selected_occurrence - 1];
    let lines = source.lines().collect::<Vec<_>>();
    let max_chars = arguments
        .get("maxChars")
        .and_then(Value::as_u64)
        .map(|value| value as usize)
        .unwrap_or(12_000)
        .clamp(1_000, 50_000);
    let mut text = String::new();
    let mut last_line = selected.start_line;
    let mut next_line = None;
    for line_number in selected.start_line..=selected.end_line {
        let formatted = format!("{line_number}: {}", lines[line_number - 1]);
        let separator = usize::from(!text.is_empty());
        if text.len() + separator + formatted.len() > max_chars {
            next_line = Some(line_number);
            break;
        }
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&formatted);
        last_line = line_number;
    }
    json!({
        "status": "success",
        "path": path_text,
        "encoding": "utf-8",
        "totalLines": lines.len(),
        "symbol": requested,
        "occurrence": selected_occurrence,
        "matchCount": matches.len(),
        "title": selected.title,
        "startLine": selected.start_line,
        "endLine": last_line,
        "symbolEndLine": selected.end_line,
        "truncated": next_line.is_some(),
        "nextLine": next_line,
        "text": text
    })
}

pub fn supports_semantic_git_diff(arguments: &Value) -> bool {
    let Some(working_directory) = arguments.get("workingDirectory").and_then(Value::as_str) else {
        return false;
    };
    let base_ref = arguments
        .get("baseRef")
        .and_then(Value::as_str)
        .unwrap_or("HEAD");
    if !Path::new(working_directory).is_dir()
        || base_ref.is_empty()
        || base_ref.starts_with('-')
        || base_ref.chars().any(char::is_whitespace)
    {
        return false;
    }
    let selected_path = arguments.get("path").and_then(Value::as_str);
    let Ok(paths) = changed_paths(Path::new(working_directory), base_ref, selected_path) else {
        return false;
    };
    paths.iter().all(|relative| {
        let extension = Path::new(relative)
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or("");
        if !supports_extension(extension) {
            return false;
        }
        let current = Path::new(working_directory).join(relative);
        !current.is_file() || fs::read_to_string(current).is_ok()
    })
}

pub fn semantic_git_diff(arguments: &Value) -> Value {
    let Some(working_directory) = arguments.get("workingDirectory").and_then(Value::as_str) else {
        return json!({ "status": "error", "message": "workingDirectory must be an existing directory." });
    };
    let working_directory = Path::new(working_directory);
    if !working_directory.is_absolute() || !working_directory.is_dir() {
        return json!({ "status": "error", "message": "workingDirectory must be an existing directory." });
    }
    let base_ref = arguments
        .get("baseRef")
        .and_then(Value::as_str)
        .unwrap_or("HEAD");
    if base_ref.is_empty() || base_ref.starts_with('-') || base_ref.chars().any(char::is_whitespace) {
        return json!({ "status": "error", "message": "baseRef must be a valid Git revision name." });
    }
    let max_changes = arguments
        .get("maxChanges")
        .and_then(Value::as_u64)
        .unwrap_or(50) as usize;
    let max_changes = max_changes.clamp(1, 100);
    let max_chars = arguments
        .get("maxChars")
        .and_then(Value::as_u64)
        .unwrap_or(12_000) as usize;
    let max_chars = max_chars.clamp(500, 20_000);
    let selected_path = arguments.get("path").and_then(Value::as_str);
    let paths = match changed_paths(working_directory, base_ref, selected_path) {
        Ok(paths) => paths,
        Err(message) => {
            return json!({ "status": "error", "message": format!("{message} Check that '{base_ref}' exists.") });
        }
    };
    let mut changes = Vec::new();
    for relative in &paths {
        let relative_path = Path::new(relative);
        let extension = relative_path
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or("");
        if !supports_extension(extension) {
            continue;
        }
        let current_path = working_directory.join(relative_path);
        if !is_within(working_directory, &current_path) {
            continue;
        }
        let before_text = run_git(
            working_directory,
            &["show", &format!("{base_ref}:{relative}")],
        )
        .ok();
        let after_text = if current_path.is_file() && current_path.metadata().is_ok_and(|meta| meta.len() <= 2 * 1024 * 1024) {
            fs::read_to_string(&current_path).ok()
        } else {
            None
        };
        let before = before_text
            .as_deref()
            .map(|source| symbol_map(relative_path, source))
            .unwrap_or_default();
        let after = after_text
            .as_deref()
            .map(|source| symbol_map(relative_path, source))
            .unwrap_or_default();
        let mut keys = before.keys().chain(after.keys()).collect::<Vec<_>>();
        keys.sort();
        keys.dedup();
        for key in keys {
            let old = before.get(key);
            let new = after.get(key);
            let (kind, symbol, qualified_name, old_line, new_line, old_signature, new_signature, signature_changed) = match (old, new) {
                (None, Some(new)) => (
                    "added",
                    new.name.clone(),
                    new.qualified_name.clone(),
                    None,
                    Some(new.start_line),
                    None,
                    Some(new.signature.clone()),
                    false,
                ),
                (Some(old), None) => (
                    "removed",
                    old.name.clone(),
                    old.qualified_name.clone(),
                    Some(old.start_line),
                    None,
                    Some(old.signature.clone()),
                    None,
                    false,
                ),
                (Some(old), Some(new)) if old.signature != new.signature || old.body_hash != new.body_hash => (
                    "modified",
                    new.name.clone(),
                    new.qualified_name.clone(),
                    Some(old.start_line),
                    Some(new.start_line),
                    Some(old.signature.clone()),
                    Some(new.signature.clone()),
                    old.signature != new.signature,
                ),
                _ => continue,
            };
            changes.push(json!({
                "kind": kind,
                "symbol": symbol,
                "qualifiedName": qualified_name,
                "path": relative,
                "oldLine": old_line,
                "newLine": new_line,
                "oldSignature": old_signature,
                "newSignature": new_signature,
                "signatureChanged": signature_changed
            }));
            if changes.len() >= max_changes * 2 {
                break;
            }
        }
        if changes.len() >= max_changes * 2 {
            break;
        }
    }
    let change_count = changes.len();
    let mut bounded = changes.into_iter().take(max_changes).collect::<Vec<_>>();
    let mut result = json!({
        "status": "success",
        "baseRef": base_ref,
        "pathCount": paths.len(),
        "changeCount": change_count,
        "returnedChangeCount": bounded.len(),
        "changes": bounded
    });
    if serde_json::to_string(&result).unwrap_or_default().len() > max_chars {
        bounded = result["changes"]
            .as_array()
            .unwrap_or(&Vec::new())
            .iter()
            .take(cmp::max(1, bounded.len() / 2))
            .cloned()
            .collect();
        result = json!({
            "status": "success",
            "baseRef": base_ref,
            "pathCount": paths.len(),
            "changeCount": change_count,
            "returnedChangeCount": bounded.len(),
            "isTruncated": true,
            "changes": bounded
        });
    }
    result
}

fn changed_paths(root: &Path, base_ref: &str, selected_path: Option<&str>) -> Result<Vec<String>, String> {
    let selected_path = selected_path.unwrap_or(".");
    let tracked = run_git(root, &["diff", "--name-only", "--no-renames", base_ref, "--", selected_path])?;
    let untracked = run_git(root, &["ls-files", "--others", "--exclude-standard", "--", selected_path])?;
    let mut paths = tracked
        .lines()
        .chain(untracked.lines())
        .filter(|line| !line.trim().is_empty())
        .map(str::to_string)
        .collect::<Vec<_>>();
    paths.sort();
    paths.dedup();
    paths.truncate(200);
    Ok(paths)
}

fn symbol_map(path: &Path, source: &str) -> HashMap<String, ExtractedSymbol> {
    let Ok(symbols) = extract(path, source) else {
        return HashMap::new();
    };
    let mut occurrences = HashMap::<String, usize>::new();
    symbols
        .into_iter()
        .map(|symbol| {
            let occurrence = occurrences.entry(symbol.qualified_name.clone()).or_insert(0);
            *occurrence += 1;
            (format!("{}#{}", symbol.qualified_name, occurrence), symbol)
        })
        .collect()
}

fn run_git(root: &Path, arguments: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .current_dir(root)
        .env("GIT_PAGER", "cat")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(["--no-pager"].iter().copied().chain(arguments.iter().copied()))
        .output()
        .map_err(|error| format!("Unable to start git: {error}"))?;
    if output.status.success() {
        String::from_utf8(output.stdout).map_err(|error| format!("Git output is not UTF-8: {error}"))
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

fn is_within(root: &Path, candidate: &Path) -> bool {
    let normalized_root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let normalized_candidate = candidate
        .canonicalize()
        .unwrap_or_else(|_| candidate.to_path_buf());
    normalized_candidate.strip_prefix(normalized_root).is_ok()
}

pub fn extract(path: &Path, source: &str) -> Result<Vec<ExtractedSymbol>, String> {
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !supports_extension(&extension) {
        return Err(format!("Tree-sitter does not support .{extension} files."));
    }
    let language = if extension == "cs" {
        tree_sitter_c_sharp::LANGUAGE.into()
    } else if extension == "tsx" {
        tree_sitter_typescript::LANGUAGE_TSX.into()
    } else {
        tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into()
    };
    let mut parser = Parser::new();
    parser
        .set_language(&language)
        .map_err(|error| format!("Could not initialize Tree-sitter: {error}"))?;
    let tree = parser
        .parse(source, None)
        .ok_or("Tree-sitter did not return a syntax tree")?;
    let mut symbols = Vec::new();
    let mut scope = Vec::new();
    visit(tree.root_node(), &tree, source, &extension, &mut scope, &mut symbols);
    Ok(symbols)
}

pub fn references(path: &Path, source: &str) -> Result<Vec<ReferencedName>, String> {
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !supports_extension(&extension) {
        return Err(format!("Tree-sitter does not support .{extension} files."));
    }
    let language = if extension == "cs" {
        tree_sitter_c_sharp::LANGUAGE.into()
    } else if extension == "tsx" {
        tree_sitter_typescript::LANGUAGE_TSX.into()
    } else {
        tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into()
    };
    let mut parser = Parser::new();
    parser
        .set_language(&language)
        .map_err(|error| format!("Could not initialize Tree-sitter: {error}"))?;
    let tree = parser
        .parse(source, None)
        .ok_or("Tree-sitter did not return a syntax tree")?;
    let mut references = Vec::new();
    visit_references(tree.root_node(), source, &extension, &mut references);
    Ok(references)
}

fn visit_references(node: Node, source: &str, extension: &str, output: &mut Vec<ReferencedName>) {
    let target = if extension == "cs" {
        match node.kind() {
            "invocation_expression" => node.child_by_field_name("function"),
            "object_creation_expression" => node.child_by_field_name("type"),
            _ => None,
        }
    } else {
        match node.kind() {
            "call_expression" => node.child_by_field_name("function"),
            "new_expression" => node.child_by_field_name("constructor"),
            _ => None,
        }
    };
    if let Some(target) = target
        && let Some(name) = terminal_identifier(target, source)
    {
        output.push(ReferencedName {
            name,
            line: node.start_position().row + 1,
        });
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        visit_references(child, source, extension, output);
    }
}

fn terminal_identifier(node: Node, source: &str) -> Option<String> {
    if matches!(
        node.kind(),
        "identifier"
            | "property_identifier"
            | "private_property_identifier"
            | "type_identifier"
            | "predefined_type"
    ) {
        return node.utf8_text(source.as_bytes()).ok().map(str::to_string);
    }
    if let Some(field) = node.child_by_field_name("name").or_else(|| node.child_by_field_name("property")) {
        if let Some(name) = terminal_identifier(field, source) {
            return Some(name);
        }
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor).collect::<Vec<_>>().into_iter().rev() {
        if let Some(name) = terminal_identifier(child, source) {
            return Some(name);
        }
    }
    None
}

fn visit(
    node: Node,
    tree: &Tree,
    source: &str,
    extension: &str,
    scope: &mut Vec<String>,
    output: &mut Vec<ExtractedSymbol>,
) {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        let declaration = declaration_kind(child.kind(), extension);
        if let Some((kind, name)) = declaration.and_then(|kind| declaration_name(child, kind, source)) {
            let symbol = build_symbol(tree, child, source, &name, kind, scope);
            let opens_scope = matches!(
                kind,
                SymbolKind::Class
                    | SymbolKind::Struct
                    | SymbolKind::Interface
                    | SymbolKind::Record
                    | SymbolKind::Enum
                    | SymbolKind::Namespace
            );
            output.push(symbol);
            if opens_scope {
                scope.push(name.clone());
                visit(child, tree, source, extension, scope, output);
                scope.pop();
            } else {
                visit(child, tree, source, extension, scope, output);
            }
        } else {
            visit(child, tree, source, extension, scope, output);
        }
    }
}

fn declaration_kind(node_kind: &str, extension: &str) -> Option<SymbolKind> {
    if extension == "cs" {
        match node_kind {
            "class_declaration" => Some(SymbolKind::Class),
            "struct_declaration" => Some(SymbolKind::Struct),
            "interface_declaration" => Some(SymbolKind::Interface),
            "record_declaration" => Some(SymbolKind::Record),
            "enum_declaration" => Some(SymbolKind::Enum),
            "namespace_declaration" | "file_scoped_namespace_declaration" => Some(SymbolKind::Namespace),
            "method_declaration" | "local_function_statement" => Some(SymbolKind::Method),
            "constructor_declaration" | "primary_constructor_base_type" => Some(SymbolKind::Constructor),
            "property_declaration" | "indexer_declaration" | "event_declaration" => Some(SymbolKind::Property),
            _ => None,
        }
    } else {
        match node_kind {
            "class_declaration" => Some(SymbolKind::Class),
            "interface_declaration" => Some(SymbolKind::Interface),
            "type_alias_declaration" => Some(SymbolKind::Type),
            "enum_declaration" => Some(SymbolKind::Enum),
            "function_declaration" => Some(SymbolKind::Function),
            "method_definition" => Some(SymbolKind::Method),
            "variable_declarator" => Some(SymbolKind::Function),
            _ => None,
        }
    }
}

fn declaration_name(node: Node, kind: SymbolKind, source: &str) -> Option<(SymbolKind, String)> {
    let name = node
        .child_by_field_name("name")?
        .utf8_text(source.as_bytes())
        .ok()?
        .to_string();
    if kind == SymbolKind::Function && node.kind() == "variable_declarator" {
        let value = node.child_by_field_name("value")?;
        if !matches!(value.kind(), "arrow_function" | "function_expression") {
            return None;
        }
    }
    Some((kind, name))
}

fn build_symbol(
    _tree: &Tree,
    node: Node,
    source: &str,
    name: &str,
    kind: SymbolKind,
    scope: &[String],
) -> ExtractedSymbol {
    let mut start = node.start_position().row + 1;
    start = expanded_start(node, source, start);
    let end = node.end_position().row + 1;
    let mut qualified = scope.join(".");
    if !qualified.is_empty() {
        qualified.push('.');
    }
    qualified.push_str(name);
    let signature_end = node
        .child_by_field_name("body")
        .or_else(|| node.child_by_field_name("declaration_list"))
        .map(|body| body.start_byte())
        .unwrap_or(node.end_byte());
    let signature = normalize_text(&source[node.start_byte()..cmp::min(signature_end, node.end_byte())]);
    let title: String = source[node.byte_range()]
        .lines()
        .next()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .unwrap_or(name)
        .chars()
        .take(160)
        .collect();
    let start_byte = source
        .split_inclusive('\n')
        .take(start.saturating_sub(1))
        .map(str::len)
        .sum::<usize>();
    let text = &source[start_byte..node.end_byte()];
    ExtractedSymbol {
        name: name.to_string(),
        qualified_name: qualified,
        kind,
        start_line: start,
        end_line: end,
        signature: if signature.is_empty() {
            title.clone()
        } else {
            signature
        },
        title,
        body_hash: blake3::hash(text.as_bytes()).to_hex().to_string(),
        level: scope.len() + 1,
    }
}

fn expanded_start(node: Node, source: &str, mut start: usize) -> usize {
    let mut previous = node.prev_named_sibling();
    while let Some(candidate) = previous {
        let kind = candidate.kind();
        let text = source[candidate.byte_range()].trim_start();
        let attribute = matches!(kind, "attribute_list" | "decorator" | "attribute")
            || (kind == "comment" && (text.starts_with("///") || text.starts_with("/**")));
        if !attribute || candidate.end_position().row + 1 + 1 < start {
            break;
        }
        start = candidate.start_position().row + 1;
        previous = candidate.prev_named_sibling();
    }
    if let Some(parent) = node.parent()
        && parent.kind() == "export_statement"
    {
        start = start.min(parent.start_position().row + 1);
    }
    start
}

fn normalize_text(text: &str) -> String {
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    normalized.chars().take(160).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_csharp_attributes_and_overloads() {
        let source = "[HttpGet]\npublic class Service {\n  public int Run(string value) => value.Length;\n  public long Run(int value) => value;\n}\n";
        let symbols = extract(Path::new("Service.cs"), source).unwrap();
        assert_eq!(symbols[0].name, "Service");
        assert_eq!(symbols[0].start_line, 1);
        let overloads = symbols.iter().filter(|item| item.name == "Run").collect::<Vec<_>>();
        assert_eq!(overloads.len(), 2);
        assert!(overloads.iter().all(|item| item.qualified_name == "Service.Run"));
    }

    #[test]
    fn extracts_typescript_decorators_and_arrow_functions() {
        let source = "@sealed\nexport class Service {\n  run(value: string) { return value.length; }\n}\nexport const helper = (value: number) => value + 1;\n";
        let symbols = extract(Path::new("service.ts"), source).unwrap();
        let service = symbols.iter().find(|item| item.name == "Service").unwrap();
        assert_eq!(service.start_line, 1);
        assert!(symbols.iter().any(|item| item.name == "run" && item.qualified_name == "Service.run"));
        assert!(symbols.iter().any(|item| item.name == "helper"));
    }
}
