//! Bound the decoded YAML structure, including nodes reached through aliases.

use std::{cell::Cell, fmt};

use serde::de::{DeserializeSeed, Deserializer, Error, MapAccess, SeqAccess, Visitor};

const MAX_DECODED_BYTES: usize = 512 * 1024;
const MAX_DEPTH: usize = 64;

/// Checks the decoded stream without retaining a document or expanding aliases
/// into owned strings and collections.
pub(crate) fn check(frontmatter: &str) -> Result<(), yaml_serde::Error> {
    let remaining = Cell::new(MAX_DECODED_BYTES);
    Budget {
        remaining: &remaining,
        depth: 0,
    }
    .deserialize(yaml_serde::Deserializer::from_str(frontmatter))
}

#[derive(Clone, Copy)]
struct Budget<'a> {
    remaining: &'a Cell<usize>,
    depth: usize,
}

impl Budget<'_> {
    fn charge<E: Error>(self, bytes: usize) -> Result<(), E> {
        let remaining = self
            .remaining
            .get()
            .checked_sub(bytes)
            .ok_or_else(|| E::custom("decoded YAML exceeds the frontmatter safety limit"))?;
        self.remaining.set(remaining);
        Ok(())
    }

    fn child(self) -> Self {
        Self {
            depth: self.depth + 1,
            ..self
        }
    }
}

impl<'de> DeserializeSeed<'de> for Budget<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        if self.depth > MAX_DEPTH {
            return Err(D::Error::custom(
                "decoded YAML exceeds the frontmatter nesting limit",
            ));
        }
        // Charge collection and scalar nodes, including empty values.
        self.charge(32)?;
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Budget<'_> {
    type Value = ();

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("bounded YAML frontmatter")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut values: A) -> Result<(), A::Error> {
        let child = self.child();
        while values.next_key_seed(child)?.is_some() {
            values.next_value_seed(child)?;
        }
        Ok(())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut values: A) -> Result<(), A::Error> {
        while values.next_element_seed(self.child())?.is_some() {}
        Ok(())
    }

    fn visit_str<E: Error>(self, value: &str) -> Result<(), E> {
        self.charge(value.len())
    }

    fn visit_unit<E: Error>(self) -> Result<(), E> {
        Ok(())
    }

    fn visit_bool<E: Error>(self, _: bool) -> Result<(), E> {
        Ok(())
    }

    fn visit_i64<E: Error>(self, _: i64) -> Result<(), E> {
        Ok(())
    }

    fn visit_u64<E: Error>(self, _: u64) -> Result<(), E> {
        Ok(())
    }

    fn visit_i128<E: Error>(self, _: i128) -> Result<(), E> {
        Ok(())
    }

    fn visit_u128<E: Error>(self, _: u128) -> Result<(), E> {
        Ok(())
    }

    fn visit_f64<E: Error>(self, _: f64) -> Result<(), E> {
        Ok(())
    }
}
