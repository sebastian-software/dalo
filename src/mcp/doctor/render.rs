//! The JSON document and the text rendering of `doctor`. The text rendering
//! escapes messages and hints, which can carry entry names and paths from
//! harness files (see [`escape_field`]).

use serde_json::{Value, json};

use super::{Check, Doctor, Severity};
use crate::mcp::output::escape_field;

fn check_json(check: &Check) -> Value {
    json!({
        "check": check.check.as_str(),
        "severity": check.severity.as_str(),
        "harness": check.harness.map(|harness| harness.as_str()),
        "server": check.server,
        "code": check.code,
        "message": check.message,
        "hint": check.hint,
        "verified": check.verified,
    })
}

/// The `data` document.
pub fn json(doctor: &Doctor) -> Value {
    json!({
        "store": doctor.store.to_string_lossy(),
        "repository": doctor.repository.as_ref().map(|path| path.to_string_lossy()),
        "auth": doctor.auth,
        "summary": {
            "ok": doctor.count(Severity::Ok),
            "warn": doctor.count(Severity::Warn),
            "error": doctor.count(Severity::Error),
        },
        "checks": doctor.checks.iter().map(check_json).collect::<Vec<_>>(),
    })
}

/// The text rendering: one line per check (severity, check, harness,
/// message, error code), its hint indented below, then a summary.
pub fn text(doctor: &Doctor) -> String {
    let mut lines = Vec::new();
    for check in &doctor.checks {
        let mut line = format!("{}\t{}", check.severity.as_str(), check.check.as_str());
        if let Some(harness) = check.harness {
            line.push_str(&format!("\t{}", harness.as_str()));
        }
        line.push_str(&format!("\t{}", escape_field(&check.message)));
        if let Some(code) = check.code {
            line.push_str(&format!(" [{code}]"));
        }
        lines.push(line);
        if let Some(hint) = &check.hint {
            lines.push(format!("  hint: {}", escape_field(hint)));
        }
    }
    lines.push(format!(
        "{} ok, {} warn, {} error",
        doctor.count(Severity::Ok),
        doctor.count(Severity::Warn),
        doctor.count(Severity::Error)
    ));
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::doctor::CheckId;

    #[test]
    fn messages_and_hints_should_not_forge_lines() {
        let mut check = Check::warn(
            CheckId::Store,
            "entry `a\u{202e}b\u{2028}c\u{202f}d\ne\u{e0041}f\u{200c}g` mu\u{308}st",
        );
        check.hint = Some("\u{308}run `x\\n`".to_owned());
        let doctor = Doctor {
            store: "/s".into(),
            repository: None,
            auth: false,
            checks: vec![check],
        };
        let text = text(&doctor);
        assert_eq!(
            text,
            "warn\tstore\tentry `a\\u{202e}b\\u{2028}c\\u{202f}d\\ne\\u{e0041}f\\u{200c}g` mu\u{308}st\n  \
             hint: \\u{308}run `x\\n`\n0 ok, 1 warn, 0 error"
        );
        // JSON keeps the values as they are.
        let document = json(&doctor);
        assert_eq!(document["checks"][0]["message"], doctor.checks[0].message);
        assert_eq!(document["checks"][0]["hint"], "\u{308}run `x\\n`");
    }
}
