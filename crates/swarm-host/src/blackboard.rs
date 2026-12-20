use std::collections::BTreeMap;

use serde_json::Value;

/// Cross-step context store holding JSON results from previous steps.
#[derive(Clone, Debug, Default)]
pub struct Blackboard {
    entries: BTreeMap<String, Value>,
}

impl Blackboard {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, key: impl Into<String>, value: Value) {
        self.entries.insert(key.into(), value);
    }

    pub fn get(&self, path: &str) -> Option<&Value> {
        let mut parts = path.split('.');
        let root = parts.next()?;
        let mut cur = self.entries.get(root)?;
        for seg in parts {
            cur = cur.get(seg)?;
        }
        Some(cur)
    }

    /// Replace `{{key}}` or `{{key.nested.field}}` placeholders with stored values.
    /// Unknown placeholders are left untouched so callers can inspect them.
    pub fn resolve_template(&self, input: &str) -> String {
        let mut out = String::with_capacity(input.len());
        let mut rest = input;
        while let Some(start) = rest.find("{{") {
            out.push_str(&rest[..start]);
            let after_open = &rest[start + 2..];
            if let Some(end) = after_open.find("}}") {
                let raw_expr = after_open[..end].trim();
                let (expr, json_escape) = match raw_expr.strip_suffix("|json") {
                    Some(e) => (e.trim(), true),
                    None => (raw_expr, false),
                };
                if let Some(val) = self.get(expr) {
                    if json_escape {
                        let s = match val {
                            Value::String(s) => serde_json::to_string(s).unwrap_or_default(),
                            other => other.to_string(),
                        };
                        out.push_str(&s);
                    } else {
                        match val {
                            Value::String(s) => out.push_str(s),
                            other => out.push_str(&other.to_string()),
                        }
                    }
                } else {
                    out.push_str("{{");
                    out.push_str(&after_open[..end]);
                    out.push_str("}}");
                }
                rest = &after_open[end + 2..];
            } else {
                out.push_str(&rest[start..]);
                return out;
            }
        }
        out.push_str(rest);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn resolves_nested_values_and_leaves_unknown() {
        let mut bb = Blackboard::new();
        bb.insert("1", json!({ "path": "/tmp/shot.png", "count": 3 }));
        bb.insert("latest", json!("ok"));

        let out = bb.resolve_template("open {{1.path}} ({{ 1.count }}) status={{latest}} {{missing}}");
        assert_eq!(out, "open /tmp/shot.png (3) status=ok {{missing}}");
    }
}
