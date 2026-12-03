//! The span-locating parse and splice of the Claude Code user settings file
//! (d-mcp ADR 0009, "JSON splice decision"). Pure: no file access.
//!
//! [`parse`] validates the whole file with `serde_json` (strict RFC 8259: no
//! comments, no trailing commas) and borrows every member value of the top
//! level, of `permissions` and every element of `permissions.allow|ask|deny`
//! as a `&RawValue`. Spans come from slice pointer offsets into the input. A
//! forward scan from each `{` or `[` checks the bytes between the spans
//! (only JSON whitespace, `,`, `:` and the key strings) and locates the keys,
//! which are compared decoded, so an escaped `"permissions"` key is
//! `permissions`.
//!
//! [`render`] rebuilds only the containers it changes, from slices of the
//! original text plus the inserted parts, so every byte outside a changed
//! region is kept, and foreign elements keep their text and relative order.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::ops::Range;

use serde::de::{Deserialize, Deserializer, IgnoredAny, MapAccess, Visitor};
use serde_json::value::RawValue;

use super::{EditSet, Op, Refusal, RuleArray, RuleOutcome, RuleResult};

/// The key of the permissions object.
const PERMISSIONS: &str = "permissions";

/// One member of an object, or one element of an array (then `start` and
/// `value_start` are equal).
#[derive(Debug, Clone)]
struct Item {
    /// The start of the key (or of the element).
    start: usize,
    /// The start of the value.
    value_start: usize,
    /// The end of the value (exclusive).
    end: usize,
}

/// An object or an array: the positions of its brackets and its items.
#[derive(Debug, Clone)]
struct Container {
    /// The index of the opening `{` or `[`.
    open: usize,
    /// The index of the closing `}` or `]`.
    close: usize,
    items: Vec<Item>,
}

/// One of the three rule arrays.
struct Array {
    /// The index of its member in the permissions object.
    member: usize,
    container: Container,
    /// The decoded elements; `None` for a non-string element (foreign).
    elements: Vec<Option<String>>,
}

/// The permissions object.
struct Permissions {
    /// The index of its member in the top-level object.
    member: usize,
    container: Container,
    /// The rule arrays, indexed by [`RuleArray::index`].
    arrays: [Option<Array>; 3],
}

/// A parsed settings file: spans only, no foreign key or value is kept
/// apart from the decoded rule array elements.
pub(super) struct Document<'a> {
    text: &'a str,
    top: Container,
    permissions: Option<Permissions>,
}

/// The top-level object of a new file.
pub(super) const EMPTY_OBJECT: &str = "{}";

/// The member values of a JSON object, borrowed raw; keys are skipped here
/// and decoded by the scan.
struct RawMembers<'a>(Vec<&'a RawValue>);

impl<'de> Deserialize<'de> for RawMembers<'de> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct MembersVisitor;
        impl<'de> Visitor<'de> for MembersVisitor {
            type Value = RawMembers<'de>;
            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a JSON object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut values = Vec::new();
                while map.next_key::<IgnoredAny>()?.is_some() {
                    values.push(map.next_value::<&'de RawValue>()?);
                }
                Ok(RawMembers(values))
            }
        }
        deserializer.deserialize_map(MembersVisitor)
    }
}

fn is_ws(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r')
}

fn skip_ws(bytes: &[u8], mut pos: usize) -> usize {
    while bytes.get(pos).copied().is_some_and(is_ws) {
        pos += 1;
    }
    pos
}

/// The end (exclusive) of the JSON string starting at `start`.
fn string_end(bytes: &[u8], start: usize) -> Option<usize> {
    if bytes.get(start) != Some(&b'"') {
        return None;
    }
    let mut pos = start + 1;
    loop {
        match bytes.get(pos)? {
            b'\\' => pos += 2,
            b'"' => return Some(pos + 1),
            _ => pos += 1,
        }
    }
}

/// The span of `inner`, a slice of `text`, as byte offsets into `text`.
fn span(text: &str, inner: &str) -> Result<Range<usize>, Refusal> {
    let start = (inner.as_ptr() as usize)
        .checked_sub(text.as_ptr() as usize)
        .filter(|start| start + inner.len() <= text.len())
        .ok_or(Refusal::InvalidJson)?;
    Ok(start..start + inner.len())
}

/// Scans the object at `open..=close` whose member values are `values`, and
/// returns its items with their decoded keys.
fn scan_object(
    text: &str,
    open: usize,
    close: usize,
    values: &[Range<usize>],
) -> Result<(Container, Vec<String>), Refusal> {
    let bytes = text.as_bytes();
    let bad = || Refusal::InvalidJson;
    if bytes.get(open) != Some(&b'{') || bytes.get(close) != Some(&b'}') {
        return Err(bad());
    }
    let mut pos = skip_ws(bytes, open + 1);
    let mut items = Vec::with_capacity(values.len());
    let mut keys = Vec::with_capacity(values.len());
    for (index, value) in values.iter().enumerate() {
        let start = pos;
        let key_end = string_end(bytes, start).ok_or_else(bad)?;
        let key = serde_json::from_str::<String>(&text[start..key_end]).map_err(|_| bad())?;
        pos = skip_ws(bytes, key_end);
        if bytes.get(pos) != Some(&b':') {
            return Err(bad());
        }
        pos = skip_ws(bytes, pos + 1);
        if pos != value.start {
            return Err(bad());
        }
        items.push(Item {
            start,
            value_start: value.start,
            end: value.end,
        });
        keys.push(key);
        pos = skip_ws(bytes, value.end);
        if index + 1 < values.len() {
            if bytes.get(pos) != Some(&b',') {
                return Err(bad());
            }
            pos = skip_ws(bytes, pos + 1);
        }
    }
    if pos != close {
        return Err(bad());
    }
    Ok((Container { open, close, items }, keys))
}

/// Scans the array at `open..=close` whose elements are `values`.
fn scan_array(
    text: &str,
    open: usize,
    close: usize,
    values: &[Range<usize>],
) -> Result<Container, Refusal> {
    let bytes = text.as_bytes();
    let bad = || Refusal::InvalidJson;
    if bytes.get(open) != Some(&b'[') || bytes.get(close) != Some(&b']') {
        return Err(bad());
    }
    let mut pos = skip_ws(bytes, open + 1);
    let mut items = Vec::with_capacity(values.len());
    for (index, value) in values.iter().enumerate() {
        if pos != value.start {
            return Err(bad());
        }
        items.push(Item {
            start: value.start,
            value_start: value.start,
            end: value.end,
        });
        pos = skip_ws(bytes, value.end);
        if index + 1 < values.len() {
            if bytes.get(pos) != Some(&b',') {
                return Err(bad());
            }
            pos = skip_ws(bytes, pos + 1);
        }
    }
    if pos != close {
        return Err(bad());
    }
    Ok(Container { open, close, items })
}

/// Parses the object at `range` (a value span of `text`).
fn parse_object(text: &str, range: Range<usize>) -> Result<(Container, Vec<String>), Refusal> {
    let raw = &text[range.clone()];
    let members = serde_json::from_str::<RawMembers<'_>>(raw).map_err(|_| Refusal::InvalidJson)?;
    let values = members
        .0
        .iter()
        .map(|value| span(text, value.get()))
        .collect::<Result<Vec<_>, _>>()?;
    scan_object(text, range.start, range.end - 1, &values)
}

/// The index of the only member named `name`; `None` when there is none.
fn unique_member(keys: &[String], name: &str) -> Result<Option<usize>, Refusal> {
    let mut found = keys
        .iter()
        .enumerate()
        .filter(|(_, key)| key.as_str() == name)
        .map(|(index, _)| index);
    let first = found.next();
    if found.next().is_some() {
        return Err(Refusal::DuplicateKey);
    }
    Ok(first)
}

/// Parses a settings file strictly (see the module documentation).
///
/// # Errors
///
/// The [`Refusal`] for invalid JSON, a top level that is not an object, a
/// `permissions` value that is not an object, a rule list that is not an
/// array, or a duplicate key on the path `permissions` /
/// `permissions.<array>`.
pub(super) fn parse(bytes: &[u8]) -> Result<Document<'_>, Refusal> {
    let text = std::str::from_utf8(bytes).map_err(|_| Refusal::InvalidJson)?;
    if serde_json::from_str::<IgnoredAny>(text).is_err() {
        return Err(Refusal::InvalidJson);
    }
    let raw = bytes.iter().position(|byte| !is_ws(*byte));
    let end = bytes.iter().rposition(|byte| !is_ws(*byte));
    let (Some(open), Some(last)) = (raw, end) else {
        return Err(Refusal::InvalidJson);
    };
    if bytes[open] != b'{' {
        return Err(Refusal::NotAnObject);
    }
    let (top, keys) = parse_object(text, open..last + 1)?;
    let Some(member) = unique_member(&keys, PERMISSIONS)? else {
        return Ok(Document {
            text,
            top,
            permissions: None,
        });
    };
    let item = &top.items[member];
    let value = item.value_start..item.end;
    if bytes[value.start] != b'{' {
        return Err(Refusal::PermissionsNotAnObject);
    }
    let (container, keys) = parse_object(text, value)?;
    let mut arrays: [Option<Array>; 3] = [None, None, None];
    for array in RuleArray::ALL {
        let Some(index) = unique_member(&keys, array.key())? else {
            continue;
        };
        let item = &container.items[index];
        if bytes[item.value_start] != b'[' {
            return Err(Refusal::RuleListNotAnArray(array));
        }
        let raw = &text[item.value_start..item.end];
        let values =
            serde_json::from_str::<Vec<&RawValue>>(raw).map_err(|_| Refusal::InvalidJson)?;
        let spans = values
            .iter()
            .map(|value| span(text, value.get()))
            .collect::<Result<Vec<_>, _>>()?;
        let elements = values
            .iter()
            .map(|value| serde_json::from_str::<String>(value.get()).ok())
            .collect();
        arrays[array.index()] = Some(Array {
            member: index,
            container: scan_array(text, item.value_start, item.end - 1, &spans)?,
            elements,
        });
    }
    Ok(Document {
        text,
        top,
        permissions: Some(Permissions {
            member,
            container,
            arrays,
        }),
    })
}

impl Document<'_> {
    fn array(&self, array: RuleArray) -> Option<&Array> {
        self.permissions.as_ref()?.arrays[array.index()].as_ref()
    }

    /// Whether `permissions.<array>` exists.
    pub(super) fn has_array(&self, array: RuleArray) -> bool {
        self.array(array).is_some()
    }

    /// How many elements of `array` decode to `rule`.
    pub(super) fn count(&self, array: RuleArray, rule: &str) -> usize {
        self.array(array).map_or(0, |array| {
            array
                .elements
                .iter()
                .filter(|element| element.as_deref() == Some(rule))
                .count()
        })
    }

    /// The decoded string elements of `array` with their occurrence counts,
    /// for the presence query.
    pub(super) fn counts(&self, array: RuleArray) -> BTreeMap<String, usize> {
        let mut counts = BTreeMap::new();
        if let Some(array) = self.array(array) {
            for element in array.elements.iter().flatten() {
                *counts.entry(element.clone()).or_insert(0) += 1;
            }
        }
        counts
    }

    /// The file's first line ending, or `\n`.
    fn eol(&self) -> &'static str {
        match self.text.find('\n') {
            Some(index) if index > 0 && self.text.as_bytes()[index - 1] == b'\r' => "\r\n",
            _ => "\n",
        }
    }

    /// The leading whitespace of the first top-level member when it starts
    /// its own line, otherwise two spaces.
    fn indent_unit(&self) -> &str {
        let Some(first) = self.top.items.first() else {
            return "  ";
        };
        let lead = &self.text[self.top.open + 1..first.start];
        match lead.rfind('\n') {
            Some(index) => &lead[index + 1..],
            None => "  ",
        }
    }
}

/// What the planned edit does to one rule array.
#[derive(Debug, Default)]
struct ArrayPlan {
    /// Indices of the elements to remove.
    removed: BTreeSet<usize>,
    /// The rules to append, in order.
    added: Vec<String>,
    /// Whether the member is removed (an inserted array that became empty).
    drop_member: bool,
}

impl ArrayPlan {
    fn changed(&self) -> bool {
        !self.removed.is_empty() || !self.added.is_empty() || self.drop_member
    }
}

/// The planned edit of a document.
#[derive(Debug)]
pub(super) struct Plan {
    arrays: [ArrayPlan; 3],
    /// The result per rule, in edit-set order.
    pub(super) rules: Vec<RuleOutcome>,
    /// The arrays this edit inserts.
    pub(super) inserted: BTreeSet<RuleArray>,
    /// The inserted arrays this edit removes because they became empty.
    pub(super) removed: BTreeSet<RuleArray>,
}

impl Plan {
    /// Whether the plan changes nothing.
    pub(super) fn is_noop(&self) -> bool {
        !self.arrays.iter().any(ArrayPlan::changed)
    }

    /// The count of `rule` in `array` that the edited file must have.
    pub(super) fn expected_count(&self, document: &Document<'_>, outcome: &RuleOutcome) -> usize {
        let before = document.count(outcome.array, &outcome.rule);
        match outcome.result {
            RuleResult::Added => before + 1,
            RuleResult::Removed => before - 1,
            RuleResult::AlreadyPresent | RuleResult::Absent => before,
        }
    }
}

/// Plans `edits` against `document`: a removal takes the last decoded-equal
/// element, an addition is skipped when a decoded-equal element stays.
pub(super) fn plan(document: &Document<'_>, edits: &EditSet) -> Plan {
    let mut arrays: [ArrayPlan; 3] = Default::default();
    let mut rules = Vec::new();
    for ((array, rule), op) in &edits.ops {
        let elements = document
            .array(*array)
            .map_or(&[][..], |found| &found.elements[..]);
        let entry = &mut arrays[array.index()];
        let result = match op {
            Op::Remove => {
                let last = elements
                    .iter()
                    .enumerate()
                    .rev()
                    .find(|(index, element)| {
                        element.as_deref() == Some(rule.as_str()) && !entry.removed.contains(index)
                    })
                    .map(|(index, _)| index);
                match last {
                    Some(index) => {
                        entry.removed.insert(index);
                        RuleResult::Removed
                    }
                    None => RuleResult::Absent,
                }
            }
            Op::Add => {
                // Removals only touch other rules, so any equal element stays.
                if elements
                    .iter()
                    .any(|element| element.as_deref() == Some(rule.as_str()))
                    || entry.added.contains(rule)
                {
                    RuleResult::AlreadyPresent
                } else {
                    entry.added.push(rule.clone());
                    RuleResult::Added
                }
            }
        };
        rules.push(RuleOutcome {
            array: *array,
            rule: rule.clone(),
            result,
        });
    }
    let mut inserted = BTreeSet::new();
    let mut removed = BTreeSet::new();
    for array in RuleArray::ALL {
        let entry = &mut arrays[array.index()];
        match document.array(array) {
            None if !entry.added.is_empty() => {
                inserted.insert(array);
            }
            None => {}
            Some(found) => {
                let emptied = !entry.removed.is_empty()
                    && entry.added.is_empty()
                    && entry.removed.len() == found.elements.len();
                if emptied && edits.inserted.contains(&array) {
                    entry.drop_member = true;
                    removed.insert(array);
                }
            }
        }
    }
    Plan {
        arrays,
        rules,
        inserted,
        removed,
    }
}

/// How a rebuilt container lays out new items.
struct Layout<'a> {
    eol: &'a str,
    /// The indentation of a new item.
    child: String,
    /// The indentation of the closing bracket when an empty container grows.
    close: String,
    /// Whether new items go on the same line (a single-line array).
    inline: bool,
}

/// What happens to an existing item.
enum ItemText {
    Keep,
    Replace(String),
    Drop,
}

/// An empty container (`open`, `close`) grown to hold `appended`: line
/// ending, the items one per line, line ending.
fn grow(open: char, close: char, appended: &[String], layout: &Layout<'_>) -> String {
    if appended.is_empty() {
        return format!("{open}{close}");
    }
    let separator = format!(",{}{}", layout.eol, layout.child);
    format!(
        "{open}{}{}{}{}{}{close}",
        layout.eol,
        layout.child,
        appended.join(&separator),
        layout.eol,
        layout.close
    )
}

/// Rebuilds `container` from slices of `text`: dropped items take their
/// separator with them (the one before, or the one after for the first),
/// kept items and separators keep their bytes, and `appended` goes after
/// the last kept item.
fn rebuild(
    text: &str,
    container: &Container,
    items: &[ItemText],
    appended: &[String],
    layout: &Layout<'_>,
) -> String {
    let brackets = (
        char::from(text.as_bytes()[container.open]),
        char::from(text.as_bytes()[container.close]),
    );
    let kept: Vec<usize> = (0..container.items.len())
        .filter(|index| !matches!(items[*index], ItemText::Drop))
        .collect();
    let (Some(first), Some(last)) = (container.items.first(), container.items.last()) else {
        return grow(brackets.0, brackets.1, appended, layout);
    };
    if kept.is_empty() {
        return grow(brackets.0, brackets.1, appended, layout);
    }
    let mut out = String::from(&text[container.open..first.start]);
    for (position, index) in kept.iter().enumerate() {
        let item = &container.items[*index];
        if position > 0 {
            out.push_str(&text[container.items[index - 1].end..item.start]);
        }
        match &items[*index] {
            ItemText::Replace(replacement) => out.push_str(replacement),
            ItemText::Keep | ItemText::Drop => out.push_str(&text[item.start..item.end]),
        }
    }
    for item in appended {
        if layout.inline {
            out.push_str(", ");
        } else {
            out.push(',');
            out.push_str(layout.eol);
            out.push_str(&layout.child);
        }
        out.push_str(item);
    }
    out.push_str(&text[last.end..=container.close]);
    out
}

fn literal(value: &str) -> String {
    // Encoding a string cannot fail.
    serde_json::to_string(value).unwrap_or_default()
}

fn member(key: &str, value: &str) -> String {
    format!("{}: {value}", literal(key))
}

/// Renders the edited document; `None` when the plan changes nothing.
pub(super) fn render(document: &Document<'_>, plan: &Plan) -> Option<String> {
    if plan.is_noop() {
        return None;
    }
    let text = document.text;
    let eol = document.eol();
    let unit = document.indent_unit();
    let layout = |depth: usize, inline: bool| Layout {
        eol,
        child: unit.repeat(depth),
        close: unit.repeat(depth - 1),
        inline,
    };
    let array_text = |array: RuleArray| -> Option<String> {
        let entry = &plan.arrays[array.index()];
        let literals: Vec<String> = entry.added.iter().map(|rule| literal(rule)).collect();
        match document.array(array) {
            None if literals.is_empty() => None,
            None => Some(grow('[', ']', &literals, &layout(3, false))),
            Some(found) if entry.changed() => {
                let container = &found.container;
                let single_line = !text[container.open..=container.close].contains('\n');
                let items: Vec<ItemText> = (0..container.items.len())
                    .map(|index| {
                        if entry.removed.contains(&index) {
                            ItemText::Drop
                        } else {
                            ItemText::Keep
                        }
                    })
                    .collect();
                Some(rebuild(
                    text,
                    container,
                    &items,
                    &literals,
                    &layout(3, single_line),
                ))
            }
            Some(_) => None,
        }
    };
    let new_arrays: Vec<String> = RuleArray::ALL
        .into_iter()
        .filter(|array| plan.inserted.contains(array))
        .filter_map(|array| array_text(array).map(|value| member(array.key(), &value)))
        .collect();
    let top_items: Vec<ItemText>;
    let top_appended: Vec<String>;
    match &document.permissions {
        None => {
            top_items = document.top.items.iter().map(|_| ItemText::Keep).collect();
            top_appended = vec![member(
                PERMISSIONS,
                &grow('{', '}', &new_arrays, &layout(2, false)),
            )];
        }
        Some(permissions) => {
            let mut items: Vec<ItemText> = permissions
                .container
                .items
                .iter()
                .map(|_| ItemText::Keep)
                .collect();
            for array in RuleArray::ALL {
                let Some(found) = document.array(array) else {
                    continue;
                };
                let item = &permissions.container.items[found.member];
                if plan.arrays[array.index()].drop_member {
                    items[found.member] = ItemText::Drop;
                } else if let Some(value) = array_text(array) {
                    items[found.member] = ItemText::Replace(format!(
                        "{}{value}",
                        &text[item.start..item.value_start]
                    ));
                }
            }
            let object = rebuild(
                text,
                &permissions.container,
                &items,
                &new_arrays,
                &layout(2, false),
            );
            let item = &document.top.items[permissions.member];
            top_items = document
                .top
                .items
                .iter()
                .enumerate()
                .map(|(index, _)| {
                    if index == permissions.member {
                        ItemText::Replace(format!(
                            "{}{object}",
                            &text[item.start..item.value_start]
                        ))
                    } else {
                        ItemText::Keep
                    }
                })
                .collect();
            top_appended = Vec::new();
        }
    }
    let top = rebuild(
        text,
        &document.top,
        &top_items,
        &top_appended,
        &layout(1, false),
    );
    Some(format!(
        "{}{top}{}",
        &text[..document.top.open],
        &text[document.top.close + 1..]
    ))
}
