use super::*;
use crate::mcp::next::Recovery;

use RuleArray::{Allow, Ask, Deny};
use RuleChangeKind::{Add, Keep, ReAdd, Remove, TakeOver};

const READ: &str = "mcp__gh__read";
const WRITE: &str = "mcp__gh__write";
const DELETE: &str = "mcp__gh__delete";

fn desired(rules: &[(&str, RuleArray)]) -> BTreeMap<String, RuleArray> {
    rules
        .iter()
        .map(|(rule, array)| ((*rule).to_owned(), *array))
        .collect()
}

fn owned(rules: &[(RuleArray, &str)]) -> BTreeSet<(RuleArray, String)> {
    rules
        .iter()
        .map(|(array, rule)| (*array, (*rule).to_owned()))
        .collect()
}

/// `(array, rule, change, action, outcome)` of every planned rule.
type Row = (
    RuleArray,
    &'static str,
    RuleChangeKind,
    RuleAction,
    RuleOutcome,
);

fn plan(
    want: Option<&BTreeMap<String, RuleArray>>,
    own: &BTreeSet<(RuleArray, String)>,
    present: &[(RuleArray, &str)],
    mode: RuleMode,
    take_over: bool,
) -> Vec<PlannedRule> {
    let present = owned(present);
    let count =
        |array: RuleArray, rule: &str| usize::from(present.contains(&(array, rule.to_owned())));
    plan_rules(&RuleInput {
        desired: want,
        owned: own,
        count: &count,
        mode,
        take_over,
    })
}

fn rows(
    rules: &[PlannedRule],
) -> Vec<(RuleArray, String, RuleChangeKind, RuleAction, RuleOutcome)> {
    rules
        .iter()
        .map(|rule| {
            (
                rule.array,
                rule.rule.clone(),
                rule.change,
                rule.action,
                rule.outcome,
            )
        })
        .collect()
}

fn expect(rules: &[PlannedRule], expected: &[Row]) {
    let expected: Vec<_> = expected
        .iter()
        .map(|(array, rule, change, action, outcome)| {
            (*array, (*rule).to_owned(), *change, *action, *outcome)
        })
        .collect();
    assert_eq!(rows(rules), expected);
}

const PLANNED: RuleOutcome = RuleOutcome::Planned;

#[test]
fn the_mode_should_follow_the_entry_operation() {
    for operation in [
        Operation::Add,
        Operation::Update,
        Operation::Unchanged,
        Operation::Vanished,
        Operation::Remove,
        Operation::Orphaned,
    ] {
        assert_eq!(RuleMode::of(operation), RuleMode::Write);
    }
    for operation in [
        Operation::Collision,
        Operation::IdenticalCollision,
        Operation::Blocked,
    ] {
        assert_eq!(RuleMode::of(operation), RuleMode::Waiting);
    }
    for operation in [
        Operation::Drift,
        Operation::Held,
        Operation::Unsupported,
        Operation::LocationChanged,
    ] {
        assert_eq!(RuleMode::of(operation), RuleMode::Frozen);
    }
}

#[test]
fn new_rules_should_be_added_in_their_phase_and_kept_once_present() {
    let want = desired(&[(READ, Allow), (WRITE, Ask), (DELETE, Deny)]);
    let rules = plan(Some(&want), &owned(&[]), &[], RuleMode::Write, false);
    expect(
        &rules,
        &[
            (Allow, READ, Add, RuleAction::Add, PLANNED),
            (Ask, WRITE, Add, RuleAction::Add, PLANNED),
            (Deny, DELETE, Add, RuleAction::Add, PLANNED),
        ],
    );
    assert!(!rules[0].tightening() && rules[0].loosening());
    assert!(rules[1].tightening() && rules[2].tightening());
    let all = owned(&[(Allow, READ), (Ask, WRITE), (Deny, DELETE)]);
    let present = [(Allow, READ), (Ask, WRITE), (Deny, DELETE)];
    let kept = plan(Some(&want), &all, &present, RuleMode::Write, false);
    assert!(
        kept.iter()
            .all(|rule| rule.change == Keep && rule.outcome == RuleOutcome::Unchanged)
    );
    assert!(
        kept.iter()
            .all(|rule| !rule.tightening() && !rule.loosening())
    );
}

#[test]
fn owned_rules_no_longer_wanted_should_be_removed_and_a_move_is_remove_plus_add() {
    // `read` moves from allow to deny, `write` leaves the policy.
    let want = desired(&[(READ, Deny)]);
    let own = owned(&[(Allow, READ), (Ask, WRITE)]);
    let rules = plan(
        Some(&want),
        &own,
        &[(Allow, READ), (Ask, WRITE)],
        RuleMode::Write,
        false,
    );
    expect(
        &rules,
        &[
            (Allow, READ, Remove, RuleAction::Remove, PLANNED),
            (Ask, WRITE, Remove, RuleAction::Remove, PLANNED),
            (Deny, READ, Add, RuleAction::Add, PLANNED),
        ],
    );
    // A removed allow tightens, a removed ask loosens.
    assert!(rules[0].tightening());
    assert!(rules[1].loosening());
    // A server without a policy (or no longer desired) loses every owned rule.
    let gone = plan(
        Some(&desired(&[])),
        &own,
        &[(Allow, READ)],
        RuleMode::Write,
        false,
    );
    expect(
        &gone,
        &[
            (Allow, READ, Remove, RuleAction::Remove, PLANNED),
            (Ask, WRITE, Remove, RuleAction::Remove, PLANNED),
        ],
    );
}

#[test]
fn sync_rules_should_cover_the_managed_rule_table() {
    let want = desired(&[(READ, Allow), (WRITE, Ask), (DELETE, Deny)]);
    let all = owned(&[(Allow, READ), (Ask, WRITE), (Deny, DELETE)]);
    // Every owned rule is gone: deny and ask are re-added, allow is drift.
    let lost = plan(Some(&want), &all, &[], RuleMode::Write, false);
    expect(
        &lost,
        &[
            (Allow, READ, ReAdd, RuleAction::None, RuleOutcome::Drift),
            (Ask, WRITE, ReAdd, RuleAction::Add, PLANNED),
            (Deny, DELETE, ReAdd, RuleAction::Add, PLANNED),
        ],
    );
    // `--take-over` restores the allow (loosening).
    let restored = plan(Some(&want), &all, &[], RuleMode::Write, true);
    assert_eq!(restored[0].action, RuleAction::Add);
    assert!(restored[0].loosening());
    // Moved to another array by hand: the owned deny counts as removed.
    let moved = plan(
        Some(&want),
        &all,
        &[(Allow, READ), (Ask, WRITE), (Allow, DELETE)],
        RuleMode::Write,
        false,
    );
    assert_eq!(moved[2].change, ReAdd);
    assert_eq!(moved[2].action, RuleAction::Add);
    // An identical manual rule: a collision, adopted only by take-over.
    let manual = plan(
        Some(&want),
        &owned(&[]),
        &[(Allow, READ), (Deny, DELETE)],
        RuleMode::Write,
        false,
    );
    expect(
        &manual,
        &[
            (Allow, READ, Add, RuleAction::None, RuleOutcome::Collision),
            (Ask, WRITE, Add, RuleAction::Add, PLANNED),
            (Deny, DELETE, Add, RuleAction::None, RuleOutcome::Collision),
        ],
    );
    let adopted = plan(
        Some(&want),
        &owned(&[]),
        &[(Allow, READ), (Deny, DELETE)],
        RuleMode::Write,
        true,
    );
    expect(
        &adopted,
        &[
            (Allow, READ, TakeOver, RuleAction::TakeOver, PLANNED),
            (Ask, WRITE, Add, RuleAction::Add, PLANNED),
            (Deny, DELETE, TakeOver, RuleAction::TakeOver, PLANNED),
        ],
    );
    // A take-over of an allow waits for the entry step; of a deny it does not.
    assert!(adopted[0].loosening() && !adopted[0].tightening());
    assert!(adopted[2].tightening());
}

#[test]
fn frozen_and_waiting_should_keep_owned_rules_and_re_add_only_a_lost_deny_or_ask() {
    let want = desired(&[
        (READ, Allow),
        (WRITE, Ask),
        (DELETE, Deny),
        ("mcp__gh__new", Deny),
    ]);
    let own = owned(&[
        (Allow, READ),
        (Ask, WRITE),
        (Deny, DELETE),
        (Deny, "mcp__gh__old"),
    ]);
    for (mode, outcome) in [
        (RuleMode::Frozen, RuleOutcome::Frozen),
        (RuleMode::Waiting, RuleOutcome::Waiting),
    ] {
        // The allow and the ask are gone, the old deny is present.
        let rules = plan(
            Some(&want),
            &own,
            &[(Deny, DELETE), (Deny, "mcp__gh__old")],
            mode,
            true,
        );
        expect(
            &rules,
            &[
                (Allow, READ, ReAdd, RuleAction::None, outcome),
                (Ask, WRITE, ReAdd, RuleAction::Add, PLANNED),
                (Deny, DELETE, Keep, RuleAction::None, RuleOutcome::Unchanged),
                (Deny, "mcp__gh__new", Add, RuleAction::None, outcome),
                (Deny, "mcp__gh__old", Remove, RuleAction::None, outcome),
            ],
        );
        // A lost deny that is no longer wanted is re-added too while frozen.
        let lost_old = plan(Some(&want), &own, &[], mode, false);
        assert_eq!(lost_old[4].change, ReAdd);
        assert_eq!(lost_old[4].action, RuleAction::Add);
    }
    // Held: the policy is unknown, every owned rule counts as wanted.
    let held = plan(None, &own, &[(Allow, READ)], RuleMode::Frozen, false);
    expect(
        &held,
        &[
            (Allow, READ, Keep, RuleAction::None, RuleOutcome::Unchanged),
            (Ask, WRITE, ReAdd, RuleAction::Add, PLANNED),
            (Deny, DELETE, ReAdd, RuleAction::Add, PLANNED),
            (Deny, "mcp__gh__old", ReAdd, RuleAction::Add, PLANNED),
        ],
    );
}

#[test]
fn frozen_and_waiting_remove_an_owned_should_allow_that_is_no_longer_wanted() {
    // A revoked or deselected server whose entry was hand-edited (drift) or
    // waits on a collision: nothing is wanted any more.
    let none = desired(&[]);
    let own = owned(&[(Allow, READ), (Allow, "mcp__gh__gone"), (Deny, DELETE)]);
    for (mode, outcome) in [
        (RuleMode::Frozen, RuleOutcome::Frozen),
        (RuleMode::Waiting, RuleOutcome::Waiting),
    ] {
        let rules = plan(
            Some(&none),
            &own,
            &[(Allow, READ), (Deny, DELETE)],
            mode,
            false,
        );
        expect(
            &rules,
            &[
                (Allow, "mcp__gh__gone", Remove, RuleAction::Remove, PLANNED),
                (Allow, READ, Remove, RuleAction::Remove, PLANNED),
                (Deny, DELETE, Remove, RuleAction::None, outcome),
            ],
        );
        // The removal tightens: it runs before the entry step.
        assert!(
            rules
                .iter()
                .filter(|rule| rule.array == Allow)
                .all(PlannedRule::tightening)
        );
    }
}

#[test]
fn a_lost_entry_should_remove_its_owned_allow_and_skip_new_allows() {
    let want = desired(&[(READ, Allow), ("mcp__gh__list", Allow), (DELETE, Deny)]);
    let own = owned(&[(Allow, READ), (Deny, DELETE)]);
    let mut rules = plan(
        Some(&want),
        &own,
        &[(Allow, READ), (Deny, DELETE)],
        RuleMode::Write,
        false,
    );
    lose_entry(&mut rules);
    expect(
        &rules,
        &[
            (
                Allow,
                "mcp__gh__list",
                Add,
                RuleAction::None,
                RuleOutcome::Skipped,
            ),
            (Allow, READ, Remove, RuleAction::Remove, PLANNED),
            (Deny, DELETE, Keep, RuleAction::None, RuleOutcome::Unchanged),
        ],
    );
    assert!(rules[1].tightening());
}

#[test]
fn notice_parts_should_follow_the_documented_order() {
    let rule = |array, rule: &str, change, outcome| PlannedRule {
        array,
        rule: rule.to_owned(),
        change,
        action: RuleAction::None,
        outcome,
    };
    let rules = [
        rule(Allow, READ, ReAdd, RuleOutcome::Drift),
        rule(Allow, "mcp__gh__x", Add, RuleOutcome::Collision),
        rule(Ask, WRITE, Remove, RuleOutcome::Applied),
        rule(Deny, DELETE, ReAdd, RuleOutcome::Applied),
    ];
    assert_eq!(
        notice_parts("gh", &rules, &Recovery::default()),
        [
            re_add_hint("gh", &Recovery::default()),
            drift_hint("gh", &Recovery::default()),
            collision_hint("gh", &Recovery::default()),
            CLAUDE_INHERITED.to_owned()
        ]
    );
    // A move keeps a rule for the tool: nothing is inherited.
    let moved = [
        rule(Allow, READ, Remove, RuleOutcome::Applied),
        rule(Deny, READ, Add, RuleOutcome::Applied),
    ];
    assert!(notice_parts("gh", &moved, &Recovery::default()).is_empty());
    // Frozen or failed changes add no part.
    let frozen = [
        rule(Ask, WRITE, Remove, RuleOutcome::Frozen),
        rule(Deny, DELETE, ReAdd, RuleOutcome::Failed),
    ];
    assert!(notice_parts("gh", &frozen, &Recovery::default()).is_empty());
    let report = rules[3].report();
    assert_eq!(report.phase, Some(RulePhase::Tightening));
}
