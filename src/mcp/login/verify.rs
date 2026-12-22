//! The read-only check of the connection after a login.
//!
//! A login has succeeded when the harness CLI exited 0, which does not say
//! that the server accepts the tokens. While the window of the login is open,
//! Dalo therefore asks the harness once more with its own read-only command.
//! `claude mcp get` connects to the server; `codex mcp list` only knows
//! whether credentials are stored. The answer is reported and never changes
//! the state of the login or the exit code, and nothing of what the harness
//! printed is shown.

use serde::Serialize;

use super::record::{Record, State};
use super::{Action, Command};
use crate::error::shell_quote_argument;
use crate::mcp::adapter::{LoginState, Scope};
use crate::mcp::config::Harness;
use crate::mcp::state::RecordKey;
use crate::mcp::status::login_states;
use crate::mcp::target::{Registry, TargetState};

const NEEDS_LOGIN: &str = "the harness reports that the server still needs a login";
const UNKNOWN: &str = "the login state could not be determined";
const NOT_APPLICABLE: &str = "Dalo cannot read a login state for this entry";
/// Shown for a harness command that does not print as itself, because of the
/// entry name or the configuration directory.
const UNPRINTABLE_HARNESS_COMMAND: &str = "(no copyable command for this entry)";

/// What the harness said about the connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(super) struct Verification {
    state: &'static str,
    /// The harness command that was asked, without arguments.
    check: &'static str,
    /// A fixed reason, never harness output.
    detail: Option<&'static str>,
}

impl Verification {
    /// `None` for a harness whose CLI has no login Dalo can drive.
    fn of(harness: Harness, login: LoginState) -> Option<Self> {
        let (check, verified) = match harness {
            Harness::Claude => ("claude mcp get", "connected"),
            Harness::Codex => ("codex mcp list", "authenticated"),
            Harness::Antigravity => return None,
        };
        let (state, detail) = match login {
            LoginState::LoggedIn => (verified, None),
            LoginState::NeedsLogin => ("needs_login", Some(NEEDS_LOGIN)),
            LoginState::Unknown => ("unknown", Some(UNKNOWN)),
            LoginState::NotApplicable => ("unknown", Some(NOT_APPLICABLE)),
        };
        Some(Self {
            state,
            check,
            detail,
        })
    }

    /// The line of the text report.
    pub(super) fn line(&self) -> String {
        let detail = self
            .detail
            .map_or_else(String::new, |detail| format!(": {detail}"));
        format!("  verified: {} ({}){detail}\n", self.state, self.check)
    }
}

impl Command<'_> {
    /// Asks the harness about a login that has just succeeded; `None`, and no
    /// call, for every other record, once the login window has closed, and in
    /// a dry run. A check is read-only and ignores `--dry-run`. Call without
    /// any lock: the harness may take ten seconds.
    pub(super) fn verify(
        &self,
        record: &Record,
        warnings: &mut Vec<String>,
    ) -> Option<Verification> {
        if record.state != State::LoggedIn
            || record.past_expiry()
            || (self.dry_run && self.action != Action::Check)
        {
            return None;
        }
        let names = [self.server.to_owned()];
        let login = login_states(self.adapter, &self.env, &names)
            .get(self.server)
            .copied()
            .unwrap_or(LoginState::Unknown);
        let verification = Verification::of(self.harness(), login)?;
        if let Some(detail) = verification.detail {
            let mut warning = format!(
                "`{}` logged in to {}, but the connection is not verified: {detail}",
                self.server,
                self.harness().as_str()
            );
            if login != LoginState::NotApplicable {
                warning.push_str(&format!("; {}", self.follow_up()));
            }
            warnings.push(warning);
        }
        Some(verification)
    }

    /// Where to look next. `doctor` checks only the entries Dalo manages.
    fn follow_up(&self) -> String {
        let (command, place, unprintable) = if self.manages_entry() {
            let arguments = format!(
                "mcp doctor --auth --target {}",
                shell_quote_argument(&self.target.id)
            );
            (
                self.dalo_command(&arguments),
                "",
                crate::term::UNPRINTABLE_COMMAND,
            )
        } else {
            (
                self.harness_check(),
                " in a terminal",
                UNPRINTABLE_HARNESS_COMMAND,
            )
        };
        match crate::term::printable_command(&command) {
            Some(command) => format!("run `{command}`{place}"),
            None => unprintable.to_owned(),
        }
    }

    /// The harness's own check, for a terminal.
    fn harness_check(&self) -> String {
        match self.harness() {
            Harness::Codex => self.harness_command("mcp list"),
            _ => self.harness_command(&format!("mcp get -- {}", shell_quote_argument(self.server))),
        }
    }

    /// Whether Dalo owns the entry at this target's file. A state that cannot
    /// be read counts as not managed: the login itself has succeeded.
    fn manages_entry(&self) -> bool {
        let state = Registry::load(self.paths)
            .and_then(|registry| TargetState::load(self.paths, &registry));
        let (Ok(state), Ok(file)) = (state, self.target.file(&self.env)) else {
            return false;
        };
        state
            .view(Some(&self.target.id))
            .records
            .get(&RecordKey {
                harness: self.harness(),
                scope: Scope::User,
                name: self.server.to_owned(),
            })
            .is_some_and(|record| record.hashes().is_some() && record.file == file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_answer_should_map_to_a_state_and_a_fixed_detail() {
        for (harness, login, state, check, detail) in [
            (
                Harness::Claude,
                LoginState::LoggedIn,
                "connected",
                "claude mcp get",
                None,
            ),
            (
                Harness::Codex,
                LoginState::LoggedIn,
                "authenticated",
                "codex mcp list",
                None,
            ),
            (
                Harness::Claude,
                LoginState::NeedsLogin,
                "needs_login",
                "claude mcp get",
                Some(NEEDS_LOGIN),
            ),
            (
                Harness::Codex,
                LoginState::Unknown,
                "unknown",
                "codex mcp list",
                Some("the login state could not be determined"),
            ),
            (
                Harness::Claude,
                LoginState::NotApplicable,
                "unknown",
                "claude mcp get",
                Some("Dalo cannot read a login state for this entry"),
            ),
        ] {
            assert_eq!(
                Verification::of(harness, login),
                Some(Verification {
                    state,
                    check,
                    detail
                })
            );
        }
        assert_eq!(
            Verification::of(Harness::Antigravity, LoginState::Unknown),
            None
        );
    }

    #[test]
    fn the_text_should_name_the_state_the_check_and_the_reason() {
        let line = |login| Verification::of(Harness::Claude, login).unwrap().line();
        assert_eq!(
            line(LoginState::LoggedIn),
            "  verified: connected (claude mcp get)\n"
        );
        assert_eq!(
            line(LoginState::Unknown),
            "  verified: unknown (claude mcp get): the login state could not be determined\n"
        );
    }
}
