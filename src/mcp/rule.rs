//! Stable rule codes for definition, source-file and `config.toml` problems.
//!
//! A rule code names *which* rule a file broke. Problems report the code
//! together with file, line, column and field path, never the offending
//! value. The codes are part of the documented JSON contract in
//! `docs/reference.md`.

use serde::Serialize;

macro_rules! rules {
    ($($variant:ident => $code:literal,)*) => {
        /// A stable rule code.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        // Preserve upstream MCP terminology and its matching diagnostics.
        #[allow(clippy::enum_variant_names)]
        pub enum Rule {
            $(
                #[doc = concat!("`", $code, "`")]
                $variant,
            )*
        }

        impl Rule {
            /// Every rule, in declaration order.
            #[cfg(test)]
            pub const ALL: &'static [Rule] = &[$(Rule::$variant,)*];

            /// The stable code of this rule.
            #[must_use]
            pub fn code(self) -> &'static str {
                match self {
                    $(Rule::$variant => $code,)*
                }
            }

            /// Looks a rule up by its stable code.
            #[must_use]
            pub fn from_code(code: &str) -> Option<Rule> {
                match code {
                    $($code => Some(Rule::$variant),)*
                    _ => None,
                }
            }
        }
    };
}

rules! {
    // TOML and file level.
    TomlSyntax => "toml-syntax",
    NotUtf8 => "not-utf8",
    FileTooLarge => "file-too-large",
    NotRegularFile => "not-regular-file",
    Unreadable => "unreadable",
    InvalidStem => "invalid-stem",
    // Structure.
    UnknownKey => "unknown-key",
    MissingField => "missing-field",
    WrongType => "wrong-type",
    UnsupportedType => "unsupported-type",
    InvalidEnvEntry => "invalid-env-entry",
    TransportMismatch => "transport-mismatch",
    NonFiniteFloat => "non-finite-float",
    // Field rules.
    NameRule => "name-rule",
    NameMismatch => "name-mismatch",
    VariableName => "variable-name",
    HeaderName => "header-name",
    ClientSecretWithoutClientId => "client-secret-without-client-id",
    CommandRule => "command-rule",
    // URL rules.
    UrlInvalid => "url-invalid",
    UrlScheme => "url-scheme",
    UrlQuery => "url-query",
    UrlUserinfo => "url-userinfo",
    // Secret rules.
    VariableSyntax => "variable-syntax",
    SecretName => "secret-name",
    SecretPrefix => "secret-prefix",
    SecretJwt => "secret-jwt",
    SecretHex => "secret-hex",
    SecretEntropy => "secret-entropy",
    // Harness override tables (`validate`).
    OverrideKey => "override-key",
    OverrideType => "override-type",
    OverrideTransport => "override-transport",
    OverrideToolName => "override-tool-name",
    PolicyOwnershipConflict => "policy-ownership-conflict",
    // The neutral tool policy (`[tool_policy]`, d-mcp ADR 0009), in check order.
    ToolPolicyEmpty => "tool-policy-empty",
    ToolPolicyLimitToInvalid => "tool-policy-limit-to-invalid",
    ToolPolicyValueInvalid => "tool-policy-value-invalid",
    ToolPolicyToolNameTooLong => "tool-policy-tool-name-too-long",
    ToolPolicyToolNameInvalid => "tool-policy-tool-name-invalid",
    ToolPolicyFullNameTooLong => "tool-policy-full-name-too-long",
    ToolPolicyToolNameAmbiguous => "tool-policy-tool-name-ambiguous",
    ToolPolicyDottedAllow => "tool-policy-dotted-allow",
    ToolPolicyNativeConflict => "tool-policy-native-conflict",
    // `config.toml` only.
    InvalidValue => "invalid-value",
    DuplicateEntry => "duplicate-entry",
    // Notices about ignored entries in `servers/`.
    HiddenFile => "hidden-file",
    NonTomlFile => "non-toml-file",
    Subdirectory => "subdirectory",
}

impl Serialize for Rule {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.code())
    }
}

impl Rule {
    /// Returns a remediation hint for rules that have one.
    #[must_use]
    pub fn hint(self) -> Option<&'static str> {
        match self {
            Rule::UrlScheme => Some(
                "use HTTPS (for example via a TLS reverse proxy), or explicitly set transport.allow_insecure_http = true for non-loopback cleartext HTTP; adoption requires --allow-insecure-http",
            ),
            Rule::ToolPolicyFullNameTooLong => Some(
                "Claude Code leaves out a tool whose full name `mcp__<server>__<tool>` is longer than 128 characters; `limit_to = [\"codex\"]` removes the whole policy from Claude Code",
            ),
            Rule::ToolPolicyToolNameAmbiguous => Some(
                "Claude Code rewrites `.` in a tool name to `_`, so two tool names map to one Claude Code rule; keep one of them, or set `limit_to = [\"codex\"]`, which removes the whole policy from Claude Code",
            ),
            Rule::ToolPolicyDottedAllow => Some(
                "Claude Code rewrites `.` in a tool name to `_`, so an `allow` would also match the tool with the rewritten name; use `ask` or `deny`, or set `limit_to = [\"codex\"]`, which removes the whole policy from Claude Code",
            ),
            Rule::ToolPolicyNativeConflict => Some(
                "`tool_policy` is never merged with the native Codex policy keys (`tools`, `default_tools_approval_mode`, `enabled_tools`, `disabled_tools`, `approval_policy = \"local\"`); remove one of them",
            ),
            _ => None,
        }
    }
}

impl std::fmt::Display for Rule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.code())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip_and_are_unique() {
        let mut seen = std::collections::BTreeSet::new();
        for rule in Rule::ALL {
            assert_eq!(Rule::from_code(rule.code()), Some(*rule));
            assert!(seen.insert(rule.code()), "duplicate {}", rule.code());
            assert_eq!(rule.to_string(), rule.code());
        }
        assert_eq!(Rule::from_code("nope"), None);
        assert_eq!(
            serde_json::to_string(&Rule::SecretHex).unwrap(),
            "\"secret-hex\""
        );
    }
}
