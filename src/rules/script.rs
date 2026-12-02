use anyhow::{anyhow, Result};
use rhai::{CallFnOptions, Dynamic, Engine, Map, Scope, AST};

use crate::rule::{ChangeContext, ChangeKind, CheckResult, Rule};

pub struct ScriptRule {
    name: String,
    engine: Engine,
    ast: AST,
    scope: Scope<'static>,
    state: Dynamic,
    has_finalize: bool,
}

impl std::fmt::Debug for ScriptRule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScriptRule")
            .field("name", &self.name)
            .field("has_finalize", &self.has_finalize)
            .finish()
    }
}

impl ScriptRule {
    pub fn new(
        name: String,
        script_path: &str,
        params: serde_json::Map<String, serde_json::Value>,
    ) -> Result<Self> {
        let script_content = std::fs::read_to_string(script_path)
            .with_context(|| format!("Failed to read script file: {}", script_path))?;

        let mut engine = Engine::new();
        // Rhai halves its default nesting limits in debug builds; pin the
        // release values so a script compiles the same way in every build.
        engine.set_max_expr_depths(64, 32);
        register_helpers(&mut engine);

        // Each rule has its own engine, so params() returns this rule's params.
        let params = json_object_to_map(params);
        engine.register_fn("params", move || params.clone());

        let ast = engine
            .compile(&script_content)
            .map_err(|e| anyhow!("Failed to compile script '{}': {}", script_path, e))?;

        // Validate that check_change function exists with 1 parameter
        let has_check_change = ast
            .iter_functions()
            .any(|f| f.name == "check_change" && f.params.len() == 1);
        if !has_check_change {
            return Err(anyhow!(
                "Script '{}' must define a 'check_change' function with 1 parameter",
                script_path
            ));
        }

        let has_finalize = ast
            .iter_functions()
            .any(|f| f.name == "finalize" && f.params.is_empty());

        let scope = Scope::new();
        let state = Dynamic::from(Map::new());

        Ok(Self {
            name,
            engine,
            ast,
            scope,
            state,
            has_finalize,
        })
    }
}

use anyhow::Context;

/// Register helper functions into the Rhai engine.
fn register_helpers(engine: &mut Engine) {
    // Result constructors - return Maps with "type" and "message" keys
    engine.register_fn("violation", |msg: String| -> Map {
        let mut map = Map::new();
        map.insert("type".into(), Dynamic::from("violation".to_string()));
        map.insert("message".into(), Dynamic::from(msg));
        map
    });

    engine.register_fn("pass", |msg: String| -> Map {
        let mut map = Map::new();
        map.insert("type".into(), Dynamic::from("pass".to_string()));
        map.insert("message".into(), Dynamic::from(msg));
        map
    });

    engine.register_fn("warning", |msg: String| -> Map {
        let mut map = Map::new();
        map.insert("type".into(), Dynamic::from("warning".to_string()));
        map.insert("message".into(), Dynamic::from(msg));
        map
    });

    // Glob matching
    engine.register_fn("glob_match", |pattern: String, path: String| -> bool {
        match globset::Glob::new(&pattern) {
            Ok(glob) => glob.compile_matcher().is_match(&path),
            Err(_) => false,
        }
    });

    // Format validators
    engine.register_fn("validate_json", |text: String| -> bool {
        serde_json::from_str::<serde_json::Value>(&text).is_ok()
    });

    engine.register_fn("validate_csv", |text: String| -> bool {
        let mut reader = csv::Reader::from_reader(text.as_bytes());
        reader.records().all(|r| r.is_ok())
    });

    engine.register_fn("validate_yaml", |text: String| -> bool {
        serde_yaml::from_str::<serde_yaml::Value>(&text).is_ok()
    });

    engine.register_fn("validate_toml", |text: String| -> bool {
        text.parse::<toml::Value>().is_ok()
    });
}

/// Convert a JSON object from the config into a Rhai map.
fn json_object_to_map(object: serde_json::Map<String, serde_json::Value>) -> Map {
    object
        .into_iter()
        .map(|(key, value)| (key.into(), json_to_dynamic(value)))
        .collect()
}

fn json_to_dynamic(value: serde_json::Value) -> Dynamic {
    use serde_json::Value;
    match value {
        Value::Null => Dynamic::UNIT,
        Value::Bool(b) => Dynamic::from(b),
        Value::Number(n) => match n.as_i64() {
            Some(i) => Dynamic::from(i),
            None => Dynamic::from(n.as_f64().unwrap_or(f64::NAN)),
        },
        Value::String(s) => Dynamic::from(s),
        Value::Array(items) => {
            Dynamic::from(items.into_iter().map(json_to_dynamic).collect::<rhai::Array>())
        }
        Value::Object(object) => Dynamic::from(json_object_to_map(object)),
    }
}

/// Map a Rhai Dynamic return value to an optional CheckResult.
fn map_result(value: Dynamic) -> Option<CheckResult> {
    if value.is_unit() {
        return None;
    }

    if let Some(map) = value.try_cast::<Map>() {
        let result_type = map
            .get("type")
            .and_then(|v: &Dynamic| v.clone().into_string().ok())
            .unwrap_or_default();
        let message = map
            .get("message")
            .and_then(|v: &Dynamic| v.clone().into_string().ok())
            .unwrap_or_default();

        match result_type.as_str() {
            "violation" => Some(CheckResult::Violation(message)),
            "pass" => Some(CheckResult::Pass(message)),
            "warning" => Some(CheckResult::Warning(message)),
            _ => None,
        }
    } else {
        None
    }
}

/// Compute the diff information from pre-read content in a ChangeContext.
/// Returns (added_lines, deleted_lines, content_string).
fn compute_diff(ctx: &ChangeContext) -> (Vec<Dynamic>, Vec<Dynamic>, String) {
    match ctx.kind {
        ChangeKind::Addition => {
            if !ctx.is_blob || ctx.content.is_empty() {
                return (vec![], vec![], String::new());
            }
            let content = String::from_utf8_lossy(&ctx.content).to_string();
            let added_lines: Vec<Dynamic> = content
                .lines()
                .map(|l| Dynamic::from(l.to_string()))
                .collect();
            (added_lines, vec![], content)
        }
        ChangeKind::Deletion => {
            if !ctx.is_blob {
                return (vec![], vec![], String::new());
            }
            let old_content = String::from_utf8_lossy(&ctx.previous_content).to_string();
            let deleted_lines: Vec<Dynamic> = old_content
                .lines()
                .map(|l| Dynamic::from(l.to_string()))
                .collect();
            (vec![], deleted_lines, String::new())
        }
        ChangeKind::Modification | ChangeKind::Rewrite => {
            if !ctx.is_blob || ctx.previous_content.is_empty() {
                return (vec![], vec![], String::new());
            }

            let old_content = String::from_utf8_lossy(&ctx.previous_content);
            let new_content = String::from_utf8_lossy(&ctx.content).to_string();

            let diff = similar::TextDiff::from_lines(old_content.as_ref(), &new_content);
            let mut added_lines = Vec::new();
            let mut deleted_lines = Vec::new();

            for change in diff.iter_all_changes() {
                match change.tag() {
                    similar::ChangeTag::Insert => {
                        added_lines.push(Dynamic::from(
                            change.value().trim_end_matches('\n').to_string(),
                        ));
                    }
                    similar::ChangeTag::Delete => {
                        deleted_lines.push(Dynamic::from(
                            change.value().trim_end_matches('\n').to_string(),
                        ));
                    }
                    similar::ChangeTag::Equal => {}
                }
            }

            (added_lines, deleted_lines, new_content)
        }
    }
}

impl Rule for ScriptRule {
    fn name(&self) -> &str {
        &self.name
    }

    fn check_change(&mut self, ctx: &ChangeContext) -> Result<Vec<CheckResult>> {
        // Map ChangeKind to string
        let kind_str = match ctx.kind {
            ChangeKind::Addition => "addition",
            ChangeKind::Deletion => "deletion",
            ChangeKind::Modification => "modification",
            ChangeKind::Rewrite => "rewrite",
        };

        // Compute diff from pre-read content
        let (added_lines, deleted_lines, content) = compute_diff(ctx);

        // Build context map for the script
        let mut ctx_map = Map::new();
        ctx_map.insert("path".into(), Dynamic::from(ctx.path.clone()));
        ctx_map.insert("kind".into(), Dynamic::from(kind_str.to_string()));
        ctx_map.insert("added_lines".into(), Dynamic::from(added_lines));
        ctx_map.insert("deleted_lines".into(), Dynamic::from(deleted_lines));
        ctx_map.insert("content".into(), Dynamic::from(content));

        // Call script function
        let options = CallFnOptions::new()
            .eval_ast(false)
            .rewind_scope(true)
            .bind_this_ptr(&mut self.state);

        let result: Dynamic = self
            .engine
            .call_fn_with_options(
                options,
                &mut self.scope,
                &self.ast,
                "check_change",
                (Dynamic::from(ctx_map),),
            )
            .map_err(|e| anyhow!("Script '{}' check_change failed: {}", self.name, e))?;

        // Map result
        match map_result(result) {
            Some(cr) => Ok(vec![cr]),
            None => Ok(vec![]),
        }
    }

    fn finalize(&mut self) -> Result<Vec<CheckResult>> {
        if !self.has_finalize {
            return Ok(vec![]);
        }

        let options = CallFnOptions::new()
            .eval_ast(false)
            .rewind_scope(true)
            .bind_this_ptr(&mut self.state);

        let result: Dynamic = self
            .engine
            .call_fn_with_options(options, &mut self.scope, &self.ast, "finalize", ())
            .map_err(|e| anyhow!("Script '{}' finalize failed: {}", self.name, e))?;

        match map_result(result) {
            Some(cr) => Ok(vec![cr]),
            None => Ok(vec![]),
        }
    }

    fn reset(&mut self) {
        self.state = Dynamic::from(Map::new());
        self.scope = Scope::new();
    }
}
