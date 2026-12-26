//! Reading what a later version wrote. Versions of one major number read each other's state files: what this one does
//! not know it leaves out and writes back as it was, so that going back a version and forward again loses nothing.
//!
//! Three pieces, one for each kind of thing that may be new in a file:
//! - a **key**: `#[serde(flatten)] other: Map<String, Value>` in the struct (no type of its own), or
//!   [`write_keeping`] where the struct is written over the file as it is;
//! - a **word** where one of a set is expected: [`Word`];
//! - an **entry of a list** this version cannot read: [`Listed`].

use serde::de::{Deserialize, DeserializeOwned, Deserializer, Error as _, Visitor};
use serde::{Serialize, Serializer};
use serde_json::Value;
use std::cell::Cell;
use std::ops::{Deref, DerefMut};

/// The names of a struct's fields in the file, as `serde` declares them: never a list to keep by hand. Nothing for a
/// type that is not a struct or has a flattened field.
pub fn names<T: Deserialize<'static>>() -> &'static [&'static str] {
    struct Asked<'a>(&'a Cell<&'static [&'static str]>);
    impl<'de> Deserializer<'de> for Asked<'_> {
        type Error = serde::de::value::Error;
        fn deserialize_struct<V: Visitor<'de>>(
            self,
            _name: &'static str,
            fields: &'static [&'static str],
            _visitor: V,
        ) -> Result<V::Value, Self::Error> {
            self.0.set(fields);
            Err(Self::Error::custom("asked for its names only"))
        }
        fn deserialize_any<V: Visitor<'de>>(self, _visitor: V) -> Result<V::Value, Self::Error> {
            Err(Self::Error::custom("not a struct"))
        }
        serde::forward_to_deserialize_any! {
            bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf option unit
            unit_struct newtype_struct seq tuple tuple_struct map enum identifier ignored_any
        }
    }
    let fields = Cell::new(&[][..]);
    let _ = T::deserialize(Asked(&fields));
    fields.get()
}

/// One of a set of words, or a later version's word, kept as it was.
#[derive(Debug, Clone, PartialEq)]
pub enum Word<T> {
    Known(T),
    Later(Value),
}

impl<T> Word<T> {
    /// The word, when this version knows it.
    pub fn known(&self) -> Option<&T> {
        match self {
            Word::Known(word) => Some(word),
            Word::Later(_) => None,
        }
    }
}

impl<T: Serialize> Serialize for Word<T> {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        match self {
            Word::Known(word) => word.serialize(to),
            Word::Later(value) => value.serialize(to),
        }
    }
}

impl<'de, T: DeserializeOwned> Deserialize<'de> for Word<T> {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(from)?;
        Ok(match T::deserialize(&value) {
            Ok(word) => Word::Known(word),
            Err(_) => Word::Later(value),
        })
    }
}

/// A list of a state file: the entries this version reads, used as a `Vec`, and after them in the file the ones it does
/// not, as they were.
#[derive(Debug, Clone, PartialEq)]
pub struct Listed<T> {
    entries: Vec<T>,
    /// The entries of a later version.
    pub later: Vec<Value>,
}

impl<T> Default for Listed<T> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            later: Vec::new(),
        }
    }
}

impl<T> Deref for Listed<T> {
    type Target = Vec<T>;
    fn deref(&self) -> &Vec<T> {
        &self.entries
    }
}

impl<T> DerefMut for Listed<T> {
    fn deref_mut(&mut self) -> &mut Vec<T> {
        &mut self.entries
    }
}

impl<T> From<Vec<T>> for Listed<T> {
    fn from(entries: Vec<T>) -> Self {
        Self {
            entries,
            later: Vec::new(),
        }
    }
}

impl<T: Serialize> Serialize for Listed<T> {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq as _;
        let mut list = to.serialize_seq(Some(self.entries.len() + self.later.len()))?;
        for entry in &self.entries {
            list.serialize_element(entry)?;
        }
        for entry in &self.later {
            list.serialize_element(entry)?;
        }
        list.end()
    }
}

impl<'de, T: DeserializeOwned> Deserialize<'de> for Listed<T> {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let mut read = Self::default();
        for value in Vec::<Value>::deserialize(from)? {
            match T::deserialize(&value) {
                Ok(entry) => read.entries.push(entry),
                Err(_) => read.later.push(value),
            }
        }
        Ok(read)
    }
}

/// For an optional part of a file that is made anew when it is missing: a part this version cannot read is none.
pub fn or_none<'de, T: DeserializeOwned, D: Deserializer<'de>>(
    from: D,
) -> Result<Option<T>, D::Error> {
    let value = Option::<Value>::deserialize(from)?;
    Ok(value.and_then(|v| serde_json::from_value(v).ok()))
}

/// The JSON of `next`, a struct whose keys are all its own, with the keys of `before` (the file it is written over) that
/// this version does not know.
pub fn write_keeping<T: Serialize + Deserialize<'static>>(
    next: &T,
    before: Option<&[u8]>,
) -> serde_json::Result<Vec<u8>> {
    let mut value = serde_json::to_value(next)?;
    let old = before.and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok());
    if let (Value::Object(next), Some(Value::Object(old))) = (&mut value, old) {
        for (key, kept) in old {
            if !names::<T>().contains(&key.as_str()) {
                next.entry(key).or_insert(kept);
            }
        }
    }
    serde_json::to_vec(&value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Map, json};

    #[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
    #[serde(rename_all = "kebab-case")]
    enum Colour {
        Red,
    }

    #[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Entry {
        id_of: u32,
        colour: Word<Colour>,
        #[serde(flatten)]
        other: Map<String, Value>,
    }

    #[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Plain {
        since_ms: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        last_ms: Option<u64>,
    }

    #[test]
    fn everything_that_is_not_known_is_written_back() {
        let file = json!([
            {"idOf": 1, "colour": "red"},
            {"idOf": 2, "colour": "blue", "deep": {"a": [1]}},
            {"idOf": "of-a-later-shape"},
        ]);
        let list: Listed<Entry> = serde_json::from_value(file.clone()).unwrap();
        assert_eq!((list.len(), list.later.len()), (2, 1));
        assert_eq!(list[0].colour.known(), Some(&Colour::Red));
        assert_eq!(list[1].colour.known(), None);
        assert_eq!(serde_json::to_value(&list).unwrap(), file);
    }

    #[test]
    fn a_struct_written_over_its_file_keeps_the_keys_it_does_not_know() {
        assert_eq!(names::<Plain>(), ["sinceMs", "lastMs"]);
        let next = Plain {
            since_ms: 2,
            last_ms: None,
        };
        let before = br#"{"sinceMs": 1, "lastMs": 1, "later": true}"#;
        let written: Value =
            serde_json::from_slice(&write_keeping(&next, Some(before)).unwrap()).unwrap();
        // `lastMs` is this version's own to leave out.
        assert_eq!(written, json!({"sinceMs": 2, "later": true}));
        for nothing in [None, Some(&b"{"[..]), Some(&b"[]"[..])] {
            let written: Value =
                serde_json::from_slice(&write_keeping(&next, nothing).unwrap()).unwrap();
            assert_eq!(written, json!({"sinceMs": 2}));
        }
    }
}
