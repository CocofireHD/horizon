//! World-owned POI identities and compiled custom block-state membership.
use super::{PoiType, saved_poi};
use crate::chunk::BlockState;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::Arc;

/// A POI identity scoped to one prepared snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PoiIdentity {
    Vanilla(PoiType),
    Custom(u32),
}
impl From<PoiType> for PoiIdentity {
    fn from(value: PoiType) -> Self {
        Self::Vanilla(value)
    }
}
impl PoiIdentity {
    pub fn is_job(self) -> bool {
        match self {
            Self::Vanilla(p) => p.is_job(),
            Self::Custom(_) => true,
        }
    }
    pub fn max_tickets(self) -> usize {
        match self {
            Self::Vanilla(p) => p.max_tickets(),
            Self::Custom(_) => 1,
        }
    }
    pub fn valid_range(self) -> i32 {
        match self {
            Self::Vanilla(p) => p.valid_range(),
            Self::Custom(_) => 1,
        }
    }
}

/// Custom membership is resolved before publication, never on a villager tick.
/// A custom state packed for retention: its name and property strings are interned in the
/// snapshot's pool (one allocation per distinct string however many states use it), and
/// the pairs sit in one boxed slice instead of a B-tree node's per-property allocations.
/// Ordered exactly as the `BlockState` it came from (`BlockProperties` compares pair by
/// pair as strings), so the sorted `states` vec answers lookups identically.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct PackedState {
    name: Arc<str>,
    properties: Arc<[(Arc<str>, Arc<str>)]>,
}

impl PackedState {
    fn from_block(state: &BlockState, pool: &mut HashMap<String, Arc<str>>) -> Self {
        fn intern(pool: &mut HashMap<String, Arc<str>>, text: &str) -> Arc<str> {
            match pool.get(text) {
                Some(shared) => Arc::clone(shared),
                None => {
                    let shared: Arc<str> = Arc::from(text);
                    pool.insert(text.to_owned(), Arc::clone(&shared));
                    shared
                }
            }
        }
        Self {
            name: intern(pool, &state.name),
            properties: state
                .properties
                .iter()
                .map(|(key, value)| (intern(pool, key), intern(pool, value)))
                .collect(),
        }
    }

    /// This packed state against a queried one, in `BlockState` order.
    fn cmp_block(&self, state: &BlockState) -> Ordering {
        match self.name.as_ref().cmp(state.name.as_str()) {
            Ordering::Equal => {}
            other => return other,
        }
        let mut theirs = state.properties.iter();
        for (key, value) in self.properties.iter() {
            match theirs.next() {
                Some((other_key, other_value)) => {
                    match key
                        .as_ref()
                        .cmp(other_key.as_str())
                        .then_with(|| value.as_ref().cmp(other_value.as_str()))
                    {
                        Ordering::Equal => {}
                        other => return other,
                    }
                }
                None => return Ordering::Greater,
            }
        }
        if theirs.next().is_some() {
            Ordering::Less
        } else {
            Ordering::Equal
        }
    }
}

#[derive(Debug, Default)]
pub struct PoiSnapshot {
    names: Vec<Arc<str>>,
    by_name: HashMap<Arc<str>, u32>,
    /// Every distinct string the packed states use, once (see `PackedState`).
    pool: HashMap<String, Arc<str>>,
    /// (state, identity) sorted by state, as the BTreeMap this replaces ordered them.
    states: Vec<(PackedState, PoiIdentity)>,
}
impl PoiSnapshot {
    /// Compile all custom types in canonical order before assigning their slots.
    pub fn prepare(mut types: Vec<(String, Vec<BlockState>)>) -> Result<Self, String> {
        types.sort_by(|a, b| a.0.cmp(&b.0));
        let mut snapshot = Self::default();
        for (name, states) in types {
            snapshot.add(&name, states)?;
        }
        Ok(snapshot)
    }
    pub fn resolve(&self, name: &str) -> Option<PoiIdentity> {
        PoiType::from_id(name)
            .map(PoiIdentity::Vanilla)
            .or_else(|| self.by_name.get(name).copied().map(PoiIdentity::Custom))
    }
    pub fn name(&self, poi: PoiIdentity) -> Option<&str> {
        match poi {
            PoiIdentity::Vanilla(p) => Some(p.id()),
            PoiIdentity::Custom(i) => self.names.get(i as usize).map(Arc::as_ref),
        }
    }
    pub fn custom(&self, state: &BlockState) -> Option<PoiIdentity> {
        if self.states.is_empty() {
            None
        } else {
            self.states
                .binary_search_by(|(packed, _)| packed.cmp_block(state))
                .ok()
                .map(|i| self.states[i].1)
        }
    }
    pub fn classify(&self, state: &BlockState) -> Option<PoiIdentity> {
        saved_poi(state)
            .map(PoiIdentity::Vanilla)
            .or_else(|| self.custom(state))
    }
    pub fn add(
        &mut self,
        name: &str,
        states: impl IntoIterator<Item = BlockState>,
    ) -> Result<(), String> {
        if name.starts_with("minecraft:") {
            return Err(format!("reserved POI {name}"));
        }
        let index = if let Some(index) = self.by_name.get(name) {
            *index
        } else {
            let index = u32::try_from(self.names.len()).map_err(|_| "POI slots exhausted")?;
            let shared: Arc<str> = Arc::from(name);
            self.names.push(Arc::clone(&shared));
            self.by_name.insert(shared, index);
            index
        };
        let identity = PoiIdentity::Custom(index);
        for state in states {
            if let Some(old) = self.classify(&state)
                && old != identity
            {
                return Err(format!(
                    "{} already belongs to {}",
                    state.name,
                    self.name(old).unwrap_or("unknown POI")
                ));
            }
            let packed = PackedState::from_block(&state, &mut self.pool);
            match self
                .states
                .binary_search_by(|(existing, _)| existing.cmp(&packed))
            {
                Ok(i) => self.states[i].1 = identity,
                Err(i) => self.states.insert(i, (packed, identity)),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn custom_poi_slots_are_canonical() {
        for names in [["test:z", "other:a"], ["other:a", "test:z"]] {
            let snapshot = PoiSnapshot::prepare(
                names
                    .into_iter()
                    .map(|name| {
                        (
                            name.into(),
                            vec![BlockState {
                                name: name.into(),
                                properties: Default::default(),
                            }],
                        )
                    })
                    .collect(),
            )
            .unwrap();
            assert_eq!(snapshot.resolve("other:a"), Some(PoiIdentity::Custom(0)));
            assert_eq!(snapshot.resolve("test:z"), Some(PoiIdentity::Custom(1)));
            assert_eq!(
                snapshot.custom(&BlockState {
                    name: "test:z".into(),
                    properties: Default::default()
                }),
                Some(PoiIdentity::Custom(1))
            );
        }
    }
}
