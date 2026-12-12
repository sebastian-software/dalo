//! The little URL handling a login needs: splitting, percent-decoding and
//! loopback addresses. It never resolves a name.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// An absolute URL, split but not decoded.
pub(super) struct Parts<'a> {
    /// The scheme as written.
    pub scheme: &'a str,
    /// The host in lowercase, an IPv6 address in brackets.
    pub host: String,
    /// The explicit port.
    pub port: Option<u16>,
    /// The path, `/` when it is empty.
    pub path: &'a str,
    /// The query without `?`.
    pub query: &'a str,
}

/// Splits an absolute URL with a host. User info, a fragment and a malformed
/// authority are refused.
pub(super) fn split(url: &str) -> Option<Parts<'_>> {
    let (scheme, rest) = url.split_once("://")?;
    if rest.contains('#') {
        return None;
    }
    let (rest, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (authority, path) = match rest.find('/') {
        Some(position) => rest.split_at(position),
        None => (rest, "/"),
    };
    if authority.contains(['@', '\\']) {
        return None;
    }
    // An IPv6 address holds colons itself.
    let host_end = authority.rfind(']').map_or(0, |position| position + 1);
    let (host, port) = match authority[host_end..].find(':') {
        Some(position) => {
            let (host, port) = authority.split_at(host_end + position);
            let digits = &port[1..];
            if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            (host, Some(digits.parse().ok()?))
        }
        None => (authority, None),
    };
    (!host.is_empty()).then(|| Parts {
        scheme,
        host: host.to_ascii_lowercase(),
        port,
        path,
        query,
    })
}

/// The addresses of a loopback host, in the order to try them; `None` for
/// every other host. `localhost` is never resolved.
pub(super) fn loopback(host: &str) -> Option<Vec<IpAddr>> {
    if host == "localhost" {
        return Some(vec![Ipv4Addr::LOCALHOST.into(), Ipv6Addr::LOCALHOST.into()]);
    }
    let address: IpAddr = match host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
    {
        Some(host) => host.parse::<Ipv6Addr>().ok()?.into(),
        None => host.parse::<Ipv4Addr>().ok()?.into(),
    };
    address.is_loopback().then(|| vec![address])
}

/// Decodes one query name or value; `None` when it is malformed.
fn decode(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.bytes();
    while let Some(byte) = rest.next() {
        bytes.push(match byte {
            b'+' => b' ',
            b'%' => {
                let high = char::from(rest.next()?).to_digit(16)?;
                let low = char::from(rest.next()?).to_digit(16)?;
                u8::try_from(high * 16 + low).ok()?
            }
            other => other,
        });
    }
    String::from_utf8(bytes).ok()
}

/// The decoded values of the query parameter `name`; `None` when one of them
/// is malformed.
pub(super) fn values(query: &str, name: &str) -> Option<Vec<String>> {
    query
        .split('&')
        .map(|pair| pair.split_once('=').unwrap_or((pair, "")))
        .filter(|(key, _)| decode(key).as_deref() == Some(name))
        .map(|(_, value)| decode(value))
        .collect()
}

/// The single non-empty value of a query parameter.
pub(super) fn single(query: &str, name: &str) -> Option<String> {
    let mut values = values(query, name)?;
    let value = values.pop()?;
    (values.is_empty() && !value.is_empty()).then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_should_keep_the_query_and_refuse_ambiguous_authorities() {
        let parts = split("http://LOCALHOST:81/cb?a=b?c&d=/x").unwrap();
        assert_eq!(
            (parts.scheme, parts.host.as_str(), parts.port),
            ("http", "localhost", Some(81))
        );
        assert_eq!((parts.path, parts.query), ("/cb", "a=b?c&d=/x"));
        let parts = split("http://[::1]:81?x").unwrap();
        assert_eq!((parts.host.as_str(), parts.port), ("[::1]", Some(81)));
        assert_eq!(parts.path, "/");
        assert_eq!(split("http://[::1]").unwrap().port, None);
        for refused in [
            "localhost:81/cb",
            "http:///cb",
            "http://localhost:/cb",
            "http://localhost:99999/cb",
            "http://localhost:+81/cb",
            "http://me@localhost:81/cb",
            "http://localhost:81\\@evil/cb",
            "http://localhost:81/cb#x",
        ] {
            assert!(split(refused).is_none(), "{refused}");
        }
    }

    #[test]
    fn loopback_should_accept_literals_and_localhost_only() {
        assert_eq!(loopback("localhost").unwrap().len(), 2);
        assert_eq!(loopback("127.0.0.1").unwrap().len(), 1);
        assert_eq!(loopback("[::1]").unwrap().len(), 1);
        for other in ["localhost.evil.test", "10.0.0.1", "[::2]", "::1", "127.1"] {
            assert!(loopback(other).is_none(), "{other}");
        }
    }

    #[test]
    fn values_should_decode_names_and_values() {
        let query = "a=1&%61=b%2Bc+d&b&c=%zz";
        assert_eq!(values(query, "a").unwrap(), ["1", "b+c d"]);
        assert_eq!(values(query, "b").unwrap(), [""]);
        assert!(values(query, "c").is_none());
        assert!(values(query, "d").unwrap().is_empty());
        assert_eq!(single("a=1", "a").as_deref(), Some("1"));
        assert!(single(query, "a").is_none());
        assert!(single(query, "b").is_none());
    }
}
