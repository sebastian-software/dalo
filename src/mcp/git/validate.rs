//! Pure validation of stored Git remote URLs and of commit and object ids.
//!
//! Nothing here runs `git`. A rejected URL yields the broken rule only,
//! never the input, so a password or token in it is not echoed.

use std::fmt;

use crate::mcp::credential::parse_url_shape;
use crate::mcp::rule::Rule;

fn invalid<T>(rule: Rule) -> Result<T, Rule> {
    Err(rule)
}

/// Checks the syntax and the transport allow-list of a stored Git remote URL
/// (`approvals.toml`), without secret rules, so a later, stricter heuristic
/// never turns a stored file corrupt.
///
/// Accepted: `https://host/path`, `ssh://[user@]host[:port]/path`, the
/// scp-like `[user@]host:path`, `file:///path` and an absolute path. A
/// password is rejected everywhere, any user info on `https` and `file`, a
/// query or fragment (`url-query`), another scheme or a `<transport>::`
/// address such as `ext::` (`url-scheme`), a leading `-`, whitespace and
/// control characters (`url-invalid`), and an `@` in the path
/// (`url-userinfo`, it usually means a password containing `/`). A host or
/// SSH user that starts with `-` is `url-invalid`, and so is a `[` or `]`
/// in the host of the scp-like form (`[-oProxyCommand=x]:path`); an IPv6
/// host needs the `ssh://[addr]/path` form.
pub fn validate_url_syntax(text: &str) -> Result<(), Rule> {
    if text.is_empty()
        || text.starts_with('-')
        || text.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return invalid(Rule::UrlInvalid);
    }
    if text.contains(['?', '#']) {
        return invalid(Rule::UrlQuery);
    }
    let path = if text.contains("://") {
        url_form(text)?
    } else if text.starts_with('/') {
        text
    } else if text.contains("::") {
        // `ext::`, `fd::` and other remote-helper transports.
        return invalid(Rule::UrlScheme);
    } else {
        scp_form(text)?
    };
    if path.contains('@') {
        return invalid(Rule::UrlUserinfo);
    }
    Ok(())
}

/// Checks the `scheme://` form and returns its path.
fn url_form(text: &str) -> Result<&str, Rule> {
    let Some(url) = parse_url_shape(text) else {
        // A password with `/` (`user:p/ss@host`) breaks the shape.
        return invalid(if crate::mcp::credential::contains_userinfo(text) {
            Rule::UrlUserinfo
        } else {
            Rule::UrlInvalid
        });
    };
    let scheme = url.scheme.to_ascii_lowercase();
    match scheme.as_str() {
        "https" | "file" => {
            if url.userinfo.is_some() {
                return invalid(Rule::UrlUserinfo);
            }
        }
        "ssh" => {
            if let Some(user) = url.userinfo {
                if user.contains(':') {
                    return invalid(Rule::UrlUserinfo);
                }
                if user.is_empty() || user.starts_with('-') {
                    return invalid(Rule::UrlInvalid);
                }
            }
        }
        _ => return invalid(Rule::UrlScheme),
    }
    let host_ok = if scheme == "file" {
        url.host.is_empty() && url.port.is_none()
    } else {
        !url.host.is_empty() && !url.host.starts_with('-')
    };
    if !host_ok || url.path.len() < 2 {
        return invalid(Rule::UrlInvalid);
    }
    Ok(url.path)
}

/// Checks the scp-like `[user@]host:path` form and returns its path.
fn scp_form(text: &str) -> Result<&str, Rule> {
    let Some((authority, path)) = text.split_once(':') else {
        return invalid(Rule::UrlInvalid);
    };
    if authority.contains(['/', '[', ']']) {
        // A `/` makes git read a relative local path; git strips brackets
        // from the host, which would hide a leading `-` from the check
        // below.
        return invalid(Rule::UrlInvalid);
    }
    if path.contains('@') {
        // `user:password@host:path`.
        return invalid(Rule::UrlUserinfo);
    }
    let (user, host) = match authority.rsplit_once('@') {
        Some((user, host)) => (Some(user), host),
        None => (None, authority),
    };
    let user_ok = user.is_none_or(|user| !user.is_empty() && !user.starts_with('-'));
    if !user_ok || host.is_empty() || host.starts_with('-') || path.is_empty() {
        return invalid(Rule::UrlInvalid);
    }
    Ok(path)
}

/// A full commit id: 40 (SHA-1) or 64 (SHA-256) lowercase hex characters.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CommitId(String);

impl CommitId {
    /// Parses a canonical (lowercase) commit id.
    pub fn parse(text: &str) -> Option<Self> {
        is_object_id(text).then(|| Self(text.to_owned()))
    }
}

impl fmt::Display for CommitId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Whether text is a full object id: 40 or 64 lowercase hex characters.
pub fn is_object_id(text: &str) -> bool {
    matches!(text.len(), 40 | 64)
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule_of(url: &str) -> Option<Rule> {
        validate_url_syntax(url).err()
    }

    #[test]
    fn accepted_urls() {
        for url in [
            "https://github.com/me/mcp-defs.git",
            "https://git.example.com:8443/team/defs",
            "ssh://git@github.com/me/defs.git",
            "ssh://github.com:22/me/defs.git",
            "git@github.com:me/mcp-defs.git",
            "github.com:me/defs",
            "file:///srv/git/defs.git",
            "/srv/git/defs.git",
            "ssh://git@[::1]:2222/me/defs.git",
            "deploy-bot@git.internal.example.com:team/defs.git",
            // Stored URLs get no secret rules.
            "https://github.com/ghp_abcdefghijklmnopqrstuvwxyz0123456789/defs.git",
        ] {
            assert_eq!(validate_url_syntax(url), Ok(()), "{url}");
        }
    }

    #[test]
    fn rejected_urls_name_the_rule_only() {
        let cases = [
            ("", Rule::UrlInvalid),
            ("-uhttps://x/y", Rule::UrlInvalid),
            ("--upload-pack=touch /tmp/x", Rule::UrlInvalid),
            ("https://host/a b", Rule::UrlInvalid),
            (
                "https://user:hunter2@github.com/me/defs.git",
                Rule::UrlUserinfo,
            ),
            ("https://me@github.com/me/defs.git", Rule::UrlUserinfo),
            (
                "ssh://git:hunter2@github.com/me/defs.git",
                Rule::UrlUserinfo,
            ),
            ("ssh://git:p/ss@github.com/me/defs.git", Rule::UrlUserinfo),
            ("git:hunter2@github.com:me/defs.git", Rule::UrlUserinfo),
            ("file://me@/srv/defs.git", Rule::UrlUserinfo),
            ("https://host/x@y", Rule::UrlUserinfo),
            ("https://github.com/me/defs.git?token=abc", Rule::UrlQuery),
            ("https://github.com/me/defs.git#frag", Rule::UrlQuery),
            ("http://github.com/me/defs.git", Rule::UrlScheme),
            ("git://github.com/me/defs.git", Rule::UrlScheme),
            ("ext::sh -c touch% /tmp/pwned", Rule::UrlInvalid),
            ("ext::sh", Rule::UrlScheme),
            ("fd::3", Rule::UrlScheme),
            ("file://host/srv/defs.git", Rule::UrlInvalid),
            ("https:///defs.git", Rule::UrlInvalid),
            ("https://-oProxyCommand=x/defs", Rule::UrlInvalid),
            ("-oProxyCommand=x:defs", Rule::UrlInvalid),
            ("git@-oProxyCommand=x:defs", Rule::UrlInvalid),
            ("@host:defs", Rule::UrlInvalid),
            ("host:", Rule::UrlInvalid),
            ("relative/path", Rule::UrlInvalid),
            ("a/b:c", Rule::UrlInvalid),
            // Brackets in the scp-like host would hide a leading `-`.
            ("[-oProxyCommand=id]:x", Rule::UrlInvalid),
            ("git@[-oProxyCommand=id]:x", Rule::UrlInvalid),
            ("[fe80]:defs", Rule::UrlInvalid),
            ("ssh://[-oProxyCommand=id]/defs", Rule::UrlInvalid),
        ];
        for (url, rule) in cases {
            assert_eq!(rule_of(url), Some(rule), "{url}");
        }
    }

    #[test]
    fn commits() {
        let sha1 = "a".repeat(40);
        let sha256 = "0123456789abcdef".repeat(4);
        assert_eq!(CommitId::parse(&sha1).unwrap().to_string(), sha1);
        assert_eq!(CommitId::parse(&sha256).unwrap().to_string(), sha256);
        assert!(CommitId::parse(&"A".repeat(40)).is_none());
        assert!(CommitId::parse("abc").is_none());
        assert!(CommitId::parse(&"g".repeat(40)).is_none());
    }
}
