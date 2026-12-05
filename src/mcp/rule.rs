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
            pub fn code(self) -> &'static str {
                match self {
                    $(Rule::$variant => $code,)*
                }
            }

            /// Looks a rule up by its stable code.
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
    TomlSyntax => "toml_syntax",
    NotUtf8 => "not_utf8",
    FileTooLarge => "file_too_large",
    NotRegularFile => "not_regular_file",
    Unreadable => "unreadable",
    InvalidStem => "invalid_stem",
    // Structure.
    UnknownKey => "unknown_key",
    MissingField => "missing_field",
    WrongType => "wrong_type",
    UnsupportedType => "unsupported_type",
    InvalidEnvEntry => "invalid_env_entry",
    TransportMismatch => "transport_mismatch",
    NonFiniteFloat => "non_finite_float",
    // Field rules.
    NameRule => "name_rule",
    NameMismatch => "name_mismatch",
    VariableName => "variable_name",
    HeaderName => "header_name",
    ClientSecretWithoutClientId => "client_secret_without_client_id",
    CommandRule => "command_rule",
    // URL rules.
    UrlInvalid => "url_invalid",
    UrlScheme => "url_scheme",
    UrlQuery => "url_query",
    UrlUserinfo => "url_userinfo",
    // Secret rules.
    VariableSyntax => "variable_syntax",
    SecretName => "secret_name",
    SecretPrefix => "secret_prefix",
    SecretJwt => "secret_jwt",
    SecretHex => "secret_hex",
    SecretEntropy => "secret_entropy",
    // Harness override tables (`validate`).
    OverrideKey => "override_key",
    OverrideType => "override_type",
    OverrideTransport => "override_transport",
    OverrideToolName => "override_tool_name",
    PolicyOwnershipConflict => "policy_ownership_conflict",
    // The neutral tool policy (`[tool_policy]`), in check order.
    ToolPolicyEmpty => "tool_policy_empty",
    ToolPolicyLimitToInvalid => "tool_policy_limit_to_invalid",
    ToolPolicyValueInvalid => "tool_policy_value_invalid",
    ToolPolicyToolNameTooLong => "tool_policy_tool_name_too_long",
    ToolPolicyToolNameInvalid => "tool_policy_tool_name_invalid",
    ToolPolicyFullNameTooLong => "tool_policy_full_name_too_long",
    ToolPolicyToolNameAmbiguous => "tool_policy_tool_name_ambiguous",
    ToolPolicyDottedAllow => "tool_policy_dotted_allow",
    ToolPolicyNativeConflict => "tool_policy_native_conflict",
    // `config.toml` only.
    InvalidValue => "invalid_value",
    DuplicateEntry => "duplicate_entry",
    // Notices about ignored entries in `servers/`.
    HiddenFile => "hidden_file",
    NonTomlFile => "non_toml_file",
    Subdirectory => "subdirectory",
}

impl Serialize for Rule {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.code())
    }
}

impl Rule {
    /// Returns a remediation hint for rules that have one.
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
    fn codes_should_round_trip_and_are_unique() {
        let mut seen = std::collections::BTreeSet::new();
        for rule in Rule::ALL {
            assert_eq!(Rule::from_code(rule.code()), Some(*rule));
            assert!(seen.insert(rule.code()), "duplicate {}", rule.code());
            assert_eq!(rule.to_string(), rule.code());
        }
        assert_eq!(Rule::from_code("nope"), None);
        assert_eq!(
            serde_json::to_string(&Rule::SecretHex).unwrap(),
            "\"secret_hex\""
        );
    }
}
