use crate::ast::{self, ExtractedSymbol, SymbolKind};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::Path;
use std::process::Command;

#[derive(Clone)]
struct CallSite {
    caller_name: String,
    caller_symbol: String,
    file: String,
    line: usize,
}

#[derive(Clone)]
struct Seed {
    name: String,
    qualified_name: String,
    signature_changed: bool,
    public_api: bool,
}

#[derive(Clone)]
struct ImpactNode {
    caller_symbol: String,
    file: String,
    call_lines: Vec<usize>,
    depth: usize,
    impact_score: f64,
}

pub fn analyze(arguments: &Value, task_anchor: Option<&Value>) -> Value {
    let Some(working_directory) = arguments.get("workingDirectory").and_then(Value::as_str) else {
        return json!({ "status": "error", "message": "workingDirectory is required." });
    };
    let root = Path::new(working_directory);
    if !root.is_absolute() || !root.is_dir() {
        return json!({ "status": "error", "message": "workingDirectory must be an existing absolute directory." });
    }
    let max_depth = arguments
        .get("maxDepth")
        .and_then(Value::as_u64)
        .unwrap_or(3) as usize;
    let max_depth = max_depth.clamp(1, 5);
    let max_chars = arguments
        .get("maxChars")
        .and_then(Value::as_u64)
        .unwrap_or(8_000) as usize;
    let mut diff_arguments = arguments.clone();
    if diff_arguments.get("path").is_none()
        && let Some(target_path) = arguments.get("targetPath")
    {
        diff_arguments["path"] = target_path.clone();
    }
    let diff = ast::semantic_git_diff(&diff_arguments);
    if diff.get("status").and_then(Value::as_str) != Some("success") {
        return diff;
    }
    let target_symbol = arguments.get("targetSymbol").and_then(Value::as_str);
    let mut seeds = seeds_from_diff(&diff, target_symbol);
    let files = match workspace_files(root) {
        Ok(files) => files,
        Err(message) => return json!({ "status": "error", "message": message }),
    };
    let reverse_refs = build_reverse_index(root, &files);
    if seeds.is_empty() {
        seeds = vec![];
    }
    let mut queue = seeds
        .iter()
        .map(|seed| {
            let weight = if seed.signature_changed { 1.0 } else { 0.35 };
            let public_factor = if seed.public_api { 1.3 } else { 1.0 };
            (seed.name.clone(), 0, weight * public_factor)
        })
        .collect::<VecDeque<_>>();
    let mut visited = HashSet::<(String, String, String)>::new();
    let mut impacted = HashMap::<(String, String), ImpactNode>::new();
    while let Some((name, depth, weight)) = queue.pop_front() {
        if depth >= max_depth {
            continue;
        }
        let Some(calls) = reverse_refs.get(&name) else {
            continue;
        };
        for call in calls {
            let visit_key = (name.clone(), call.file.clone(), call.caller_symbol.clone());
            if !visited.insert(visit_key) {
                continue;
            }
            let score = weight * if depth == 0 { 1.0 } else { 0.55_f64.powi(depth as i32) };
            let key = (call.file.clone(), call.caller_symbol.clone());
            let entry = impacted.entry(key).or_insert_with(|| ImpactNode {
                caller_symbol: call.caller_symbol.clone(),
                file: call.file.clone(),
                call_lines: Vec::new(),
                depth: depth + 1,
                impact_score: 0.0,
            });
            entry.depth = entry.depth.min(depth + 1);
            entry.impact_score = entry.impact_score.max(score);
            if !entry.call_lines.contains(&call.line) {
                entry.call_lines.push(call.line);
            }
            queue.push_back((call.caller_name.clone(), depth + 1, score * 0.55));
        }
    }
    let mut nodes = impacted.into_values().collect::<Vec<_>>();
    nodes.sort_by(|left, right| {
        right
            .impact_score
            .total_cmp(&left.impact_score)
            .then_with(|| left.file.cmp(&right.file))
            .then_with(|| left.caller_symbol.cmp(&right.caller_symbol))
    });
    for node in &mut nodes {
        node.call_lines.sort_unstable();
        node.call_lines.dedup();
    }
    let scope_breaches = scope_breaches(root, task_anchor, &nodes);
    let affected_tests = nodes
        .iter()
        .filter(|node| is_test_file(&node.file))
        .map(|node| json!({
            "testFile": node.file,
            "matchedSymbols": [node.caller_symbol],
            "minDepth": node.depth
        }))
        .collect::<Vec<_>>();
    let omitted_callers = nodes.len().saturating_sub(15);
    let returned = nodes.into_iter().take(15).collect::<Vec<_>>();
    let mut risk_score = 0.0_f64;
    for seed in &seeds {
        risk_score += if seed.signature_changed { 35.0 } else { 8.0 };
        if seed.public_api {
            risk_score += 15.0;
        }
    }
    risk_score += returned.iter().map(|node| node.impact_score * 18.0).sum::<f64>();
    if !scope_breaches.is_empty() {
        risk_score += 35.0;
    }
    risk_score = risk_score.clamp(0.0, 100.0);
    let risk_level = if risk_score >= 80.0 {
        "Critical"
    } else if risk_score >= 50.0 {
        "High"
    } else if risk_score >= 20.0 {
        "Medium"
    } else {
        "Low"
    };
    let mut recommended_actions = Vec::new();
    if !returned.is_empty() {
        recommended_actions.push(format!(
            "Inspect {} highest-impact caller symbols before building.",
            returned.len()
        ));
    }
    if !scope_breaches.is_empty() {
        recommended_actions.push(
            "Impact extends outside Task Anchor allowedPaths; expand the scope or keep a compatible overload."
                .to_string(),
        );
    }
    if !affected_tests.is_empty() {
        recommended_actions.push("Run zuma_execute with affected_tests for the reported test files.".to_string());
    }
    if recommended_actions.is_empty() {
        recommended_actions.push("No syntactic callers were found; run the scoped regression check for the changed module.".to_string());
    }
    let result = json!({
        "status": "success",
        "resolution": "tree-sitter-simple-name",
        "riskLevel": risk_level,
        "riskScore": (risk_score * 10.0).round() / 10.0,
        "changedSeeds": seeds.iter().map(|seed| json!({
            "symbol": seed.name,
            "qualifiedName": seed.qualified_name,
            "signatureChanged": seed.signature_changed,
            "isPublicApi": seed.public_api
        })).collect::<Vec<_>>(),
        "impactedCallers": returned.iter().map(|node| json!({
            "callerSymbol": node.caller_symbol,
            "filePath": node.file,
            "callSiteLines": node.call_lines,
            "depth": node.depth,
            "impactScore": (node.impact_score * 1000.0).round() / 1000.0,
            "reason": "DirectSyntacticReference"
        })).collect::<Vec<_>>(),
        "omittedCallersCount": omitted_callers,
        "affectedTests": affected_tests,
        "scopeBreaches": scope_breaches,
        "recommendedActions": recommended_actions
    });
    if serde_json::to_string(&result).unwrap_or_default().len() <= max_chars {
        return result;
    }
    let mut bounded = result;
    if let Some(callers) = bounded.get_mut("impactedCallers").and_then(Value::as_array_mut) {
        callers.truncate(5);
    }
    bounded["isTruncated"] = Value::Bool(true);
    bounded
}

fn seeds_from_diff(diff: &Value, target_symbol: Option<&str>) -> Vec<Seed> {
    let Some(changes) = diff.get("changes").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut seeds = Vec::new();
    for change in changes {
        let Some(name) = change.get("symbol").and_then(Value::as_str) else {
            continue;
        };
        if target_symbol.is_some_and(|target| !name.eq_ignore_ascii_case(target)) {
            continue;
        }
        if seeds.iter().any(|seed: &Seed| seed.name == name) {
            continue;
        }
        let signature = change
            .get("newSignature")
            .and_then(Value::as_str)
            .or_else(|| change.get("oldSignature").and_then(Value::as_str))
            .unwrap_or("");
        seeds.push(Seed {
            name: name.to_string(),
            qualified_name: change
                .get("qualifiedName")
                .and_then(Value::as_str)
                .unwrap_or(name)
                .to_string(),
            signature_changed: change
                .get("signatureChanged")
                .and_then(Value::as_bool)
                .unwrap_or(change.get("kind").and_then(Value::as_str) == Some("removed")),
            public_api: signature.split_whitespace().any(|word| matches!(word, "public" | "export")),
        });
    }
    seeds
}

fn workspace_files(root: &Path) -> Result<Vec<String>, String> {
    let output = Command::new("git")
        .current_dir(root)
        .args(["ls-files", "--cached", "--others", "--exclude-standard", "-z"])
        .output()
        .map_err(|error| format!("Unable to list workspace files: {error}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    let mut files = String::from_utf8_lossy(&output.stdout)
        .split('\0')
        .filter(|item| !item.is_empty())
        .map(str::to_string)
        .filter(|relative| {
            let extension = Path::new(relative)
                .extension()
                .and_then(|value| value.to_str())
                .unwrap_or("");
            ast::supports_extension(extension)
        })
        .collect::<Vec<_>>();
    files.sort();
    files.truncate(2_000);
    Ok(files)
}

fn build_reverse_index(root: &Path, files: &[String]) -> HashMap<String, Vec<CallSite>> {
    let mut reverse = HashMap::<String, Vec<CallSite>>::new();
    for relative in files {
        let path = root.join(relative);
        let Ok(source) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(symbols) = ast::extract(&path, &source) else {
            continue;
        };
        let Ok(references) = ast::references(&path, &source) else {
            continue;
        };
        for reference in references {
            let caller = containing_caller(&symbols, reference.line)
                .map(|symbol| (symbol.name.clone(), symbol.qualified_name.clone()))
                .unwrap_or_else(|| (relative.clone(), relative.clone()));
            reverse.entry(reference.name).or_default().push(CallSite {
                caller_name: caller.0,
                caller_symbol: caller.1,
                file: relative.replace('\\', "/"),
                line: reference.line,
            });
        }
    }
    reverse
}

fn containing_caller(symbols: &[ExtractedSymbol], line: usize) -> Option<&ExtractedSymbol> {
    symbols
        .iter()
        .filter(|symbol| {
            line >= symbol.start_line
                && line <= symbol.end_line
                && matches!(
                    symbol.kind,
                    SymbolKind::Function | SymbolKind::Method | SymbolKind::Constructor
                )
        })
        .max_by_key(|symbol| symbol.level)
}

fn scope_breaches(root: &Path, anchor: Option<&Value>, nodes: &[ImpactNode]) -> Vec<Value> {
    let Some(allowed) = anchor
        .and_then(|value| value.get("allowedPaths"))
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
        })
        .filter(|items| !items.is_empty())
    else {
        return Vec::new();
    };
    nodes
        .iter()
        .filter(|node| {
            let path = root.join(&node.file);
            !allowed.iter().any(|allowed| is_within(Path::new(allowed), &path))
        })
        .map(|node| json!({
            "filePath": node.file,
            "symbol": node.caller_symbol,
            "depth": node.depth,
            "reason": "Impact outside Task Anchor allowedPaths"
        }))
        .take(15)
        .collect()
}

fn is_within(root: &Path, candidate: &Path) -> bool {
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let candidate = candidate.canonicalize().unwrap_or_else(|_| candidate.to_path_buf());
    candidate.strip_prefix(root).is_ok()
}

fn is_test_file(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.contains("/test/")
        || lower.contains("/tests/")
        || lower.starts_with("test/")
        || lower.starts_with("tests/")
        || lower.contains(".test.")
        || lower.contains(".spec.")
        || lower.ends_with("tests.cs")
        || lower.ends_with("test.cs")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_test_paths() {
        assert!(is_test_file("src/service.test.ts"));
        assert!(is_test_file("Tests/ServiceTests.cs"));
        assert!(!is_test_file("src/service.ts"));
    }
}
