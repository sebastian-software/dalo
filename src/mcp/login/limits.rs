//! The time limits of a login.

use std::time::Duration;

/// How long each step of a login may take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Limits {
    /// Until the harness shows its authorization URL.
    pub url: Duration,
    /// From the authorization URL until it is published: a harness that ends
    /// right after it never waited for the browser.
    pub url_grace: Duration,
    /// Until the harness gives up by itself, as both harnesses do.
    pub expiry: Duration,
    /// Until the broker ends a harness that did not give up.
    pub safety: Duration,
    /// For the outcome after a delivered callback.
    pub result: Duration,
    /// For a new broker to take its lock, as others see it. The command that
    /// started it watches the process instead.
    pub handover: Duration,
    /// For the outcome after a callback that was refused, or after the login
    /// expired.
    pub short: Duration,
    /// For an earlier broker to end.
    pub end: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            url: Duration::from_secs(30),
            url_grace: Duration::from_millis(300),
            expiry: Duration::from_secs(300),
            safety: Duration::from_secs(360),
            result: Duration::from_secs(30),
            handover: Duration::from_secs(30),
            short: Duration::from_secs(5),
            end: Duration::from_secs(10),
        }
    }
}

impl Limits {
    /// The limits of this process. Only test and debug builds read shorter
    /// ones from `DALO_MCP_LOGIN_LIMITS`, such as `url=2000,expiry=3000` in
    /// milliseconds; the broker inherits the variable.
    pub(super) fn current() -> Self {
        #[cfg(any(test, debug_assertions, feature = "failpoints"))]
        if let Ok(text) = std::env::var("DALO_MCP_LOGIN_LIMITS") {
            return Self::default().with(&text);
        }
        Self::default()
    }

    #[cfg(any(test, debug_assertions, feature = "failpoints"))]
    fn with(mut self, text: &str) -> Self {
        for (name, value) in text.split(',').filter_map(|pair| pair.split_once('=')) {
            let Ok(value) = value.parse().map(Duration::from_millis) else {
                continue;
            };
            match name {
                "url" => self.url = value,
                "url_grace" => self.url_grace = value,
                "expiry" => self.expiry = value,
                "safety" => self.safety = value,
                "result" => self.result = value,
                "handover" => self.handover = value,
                "short" => self.short = value,
                "end" => self.end = value,
                _ => {}
            }
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overrides_should_change_only_the_named_limits() {
        let limits = Limits::default().with("url=20,url_grace=7,end=x,other=1,result=5");
        assert_eq!(
            limits,
            Limits {
                url: Duration::from_millis(20),
                url_grace: Duration::from_millis(7),
                result: Duration::from_millis(5),
                ..Limits::default()
            }
        );
    }
}
