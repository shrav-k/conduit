use crate::{Error, Result, order};
use serde::{
    Deserialize, Deserializer,
    de::{MapAccess, Visitor},
};
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) struct Pairs(pub Vec<(String, Box<RawValue>)>);

impl<'de> Deserialize<'de> for Pairs {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct PairVisitor;
        impl<'de> Visitor<'de> for PairVisitor {
            type Value = Pairs;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("one JSON object")
            }
            fn visit_map<M: MapAccess<'de>>(
                self,
                mut map: M,
            ) -> std::result::Result<Pairs, M::Error> {
                let mut pairs = Vec::new();
                while let Some(pair) = map.next_entry()? {
                    pairs.push(pair);
                }
                Ok(Pairs(pairs))
            }
        }
        d.deserialize_map(PairVisitor)
    }
}

pub(crate) fn parse<'a, T: Deserialize<'a>>(bytes: &'a [u8]) -> Result<T> {
    let mut d = serde_json::Deserializer::from_slice(bytes);
    d.disable_recursion_limit();
    let value =
        T::deserialize(&mut d).map_err(|e| Error::new(format!("JSON document rule: {e}")))?;
    d.end()
        .map_err(|e| Error::new(format!("JSON document rule: {e}")))?;
    Ok(value)
}

#[derive(Clone)]
pub(crate) struct Row {
    pub ord: Option<String>,
    pub body: Vec<u8>,
    pub digest: [u8; 32],
}

impl Row {
    pub fn new(ord: Option<String>, body: Vec<u8>) -> Self {
        let digest = Sha256::digest(&body).into();
        Self { ord, body, digest }
    }
    pub fn bytes(&self, field: &str, key: &str) -> u64 {
        (field.len() + key.len() + self.ord.as_ref().map_or(0, String::len) + self.body.len())
            as u64
    }
}

#[derive(Clone, Default)]
pub(crate) struct Split {
    pub skeleton: Vec<u8>,
    pub rows: BTreeMap<(String, String), Row>,
}

fn name(out: &mut Vec<u8>, key: &str) {
    out.extend(serde_json::to_vec(key).unwrap());
    out.push(b':');
}

impl Split {
    pub fn from_document(bytes: &[u8], old: Option<&Self>) -> Result<Self> {
        let Pairs(pairs) = parse(bytes)?;
        let mut split = Self {
            skeleton: vec![b'{'],
            ..Self::default()
        };
        let mut seen = BTreeSet::new();
        for (field, body) in pairs {
            // Removing duplicates here ensures the byte comparison refuses even equal duplicates.
            if !seen.insert(field.clone()) {
                continue;
            }
            if split.skeleton.len() > 1 {
                split.skeleton.push(b',');
            }
            name(&mut split.skeleton, &field);
            match body.get().as_bytes()[0] {
                b'[' => {
                    split.skeleton.extend(b"[]");
                    let elements: Vec<Box<RawValue>> = parse(body.get().as_bytes())?;
                    let mut counts = BTreeMap::<String, usize>::new();
                    let mut rows = Vec::with_capacity(elements.len());
                    for element in elements {
                        let row = Row::new(None, element.get().as_bytes().to_vec());
                        let digest = format!("{:x}", Sha256::digest(&row.body));
                        let count = counts.entry(digest.clone()).or_default();
                        let key = format!("{digest}#{count}");
                        *count += 1;
                        rows.push((key, row));
                    }
                    let old_keys: Vec<_> = rows
                        .iter()
                        .map(|(key, _)| {
                            old.and_then(|s| s.rows.get(&(field.clone(), key.clone())))
                                .and_then(|r| r.ord.as_deref())
                        })
                        .collect();
                    for ((key, mut row), ord) in rows.into_iter().zip(order::assign(&old_keys)) {
                        row.ord = Some(ord);
                        split.rows.insert((field.clone(), key), row);
                    }
                }
                b'{' => {
                    split.skeleton.extend(b"{}");
                    let Pairs(members) = parse(body.get().as_bytes())?;
                    for (key, value) in members {
                        split.rows.insert(
                            (field.clone(), key),
                            Row::new(None, value.get().as_bytes().to_vec()),
                        );
                    }
                }
                _ => split.skeleton.extend(body.get().as_bytes()),
            }
        }
        split.skeleton.push(b'}');
        let rebuilt = split.rebuild()?;
        if rebuilt != bytes {
            let offset = rebuilt
                .iter()
                .zip(bytes)
                .position(|(a, b)| a != b)
                .unwrap_or(rebuilt.len().min(bytes.len()));
            return Err(Error::new(format!(
                "byte-exact document rule: rebuilt bytes differ at offset {offset}"
            )));
        }
        Ok(split)
    }

    pub fn rebuild(&self) -> Result<Vec<u8>> {
        let Pairs(fields) = parse(&self.skeleton)?;
        let mut out = vec![b'{'];
        for (field, value) in fields {
            if out.len() > 1 {
                out.push(b',');
            }
            name(&mut out, &field);
            let shape = value.get().as_bytes()[0];
            if shape != b'[' && shape != b'{' {
                out.extend(value.get().as_bytes());
                continue;
            }
            let mut rows: Vec<_> = self
                .rows
                .range((field.clone(), String::new())..)
                .take_while(|((f, _), _)| f == &field)
                .collect();
            if shape == b'[' {
                rows.sort_by(|(_, a), (_, b)| a.ord.cmp(&b.ord));
            }
            out.push(shape);
            for (i, ((_, key), row)) in rows.into_iter().enumerate() {
                if row.ord.is_some() != (shape == b'[') {
                    return Err(Error::new(format!(
                        "row-shape rule: field {field:?} has entry order that disagrees with the skeleton"
                    )));
                }
                if i != 0 {
                    out.push(b',');
                }
                if shape == b'{' {
                    name(&mut out, key);
                }
                out.extend(&row.body);
            }
            out.push(if shape == b'[' { b']' } else { b'}' });
        }
        out.push(b'}');
        Ok(out)
    }
}
