use super::keyed::{Order, Ordered, Seal};
use super::{RouteEdge, Target};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Index;

impl Order for Target {
    fn order(&self, other: &Self, seal: Seal) -> Ordering {
        match (self, other) {
            (Self::Module(a), Self::Module(b)) => a.order(b, seal),
            (Self::Declaration(a), Self::Declaration(b)) => a.order(b, seal),
            (Self::Module(_), Self::Declaration(_)) => Ordering::Less,
            (Self::Declaration(_), Self::Module(_)) => Ordering::Greater,
        }
    }
}

impl Order for RouteEdge {
    fn order(&self, other: &Self, seal: Seal) -> Ordering {
        self.module
            .order(&other.module, seal)
            .then_with(|| self.name.cmp(&other.name))
            .then_with(|| self.target.order(&other.target, seal))
    }
}

impl<T: Order> Order for Option<T> {
    fn order(&self, other: &Self, seal: Seal) -> Ordering {
        match (self, other) {
            (Some(a), Some(b)) => a.order(b, seal),
            (None, None) => Ordering::Equal,
            (None, Some(_)) => Ordering::Less,
            (Some(_), None) => Ordering::Greater,
        }
    }
}

pub(super) fn sort_by_order<K: Order>(items: &mut [K]) {
    items.sort_by(|a, b| a.order(b, Seal));
}

#[derive(Clone, Debug)]
pub(super) struct OrderedMap<K, V>(BTreeMap<Ordered<K>, V>);

impl<K, V> Default for OrderedMap<K, V> {
    fn default() -> Self {
        Self(BTreeMap::new())
    }
}

impl<K: Order + Clone, V> OrderedMap<K, V> {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn get(&self, key: &K) -> Option<&V> {
        self.0.get(&Ordered(key.clone()))
    }

    pub(super) fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        self.0.get_mut(&Ordered(key.clone()))
    }

    pub(super) fn contains_key(&self, key: &K) -> bool {
        self.0.contains_key(&Ordered(key.clone()))
    }

    pub(super) fn insert(&mut self, key: K, value: V) -> Option<V> {
        self.0.insert(Ordered(key), value)
    }

    pub(super) fn entry_or_default(&mut self, key: K) -> &mut V
    where
        V: Default,
    {
        self.0.entry(Ordered(key)).or_default()
    }

    pub(super) fn len(&self) -> usize {
        self.0.len()
    }

    pub(super) fn keys(&self) -> impl Iterator<Item = &K> {
        self.0.keys().map(|key| &key.0)
    }

    pub(super) fn values(&self) -> impl Iterator<Item = &V> {
        self.0.values()
    }

    pub(super) fn into_values(self) -> impl Iterator<Item = V> {
        self.0.into_values()
    }
}

impl<K: Order + Clone, V> Index<&K> for OrderedMap<K, V> {
    type Output = V;

    fn index(&self, key: &K) -> &V {
        self.get(key).expect("a key of the map")
    }
}

#[derive(Clone, Debug)]
pub(super) struct OrderedSet<K>(BTreeSet<Ordered<K>>);

impl<K> Default for OrderedSet<K> {
    fn default() -> Self {
        Self(BTreeSet::new())
    }
}

impl<K: Order + Clone> OrderedSet<K> {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn of(key: K) -> Self {
        Self(BTreeSet::from([Ordered(key)]))
    }

    pub(super) fn contains(&self, key: &K) -> bool {
        self.0.contains(&Ordered(key.clone()))
    }

    pub(super) fn insert(&mut self, key: K) -> bool {
        self.0.insert(Ordered(key))
    }

    pub(super) fn len(&self) -> usize {
        self.0.len()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn first(&self) -> Option<&K> {
        self.0.first().map(|key| &key.0)
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = &K> {
        self.0.iter().map(|key| &key.0)
    }
}

impl<K: Order + Clone> Extend<K> for OrderedSet<K> {
    fn extend<I: IntoIterator<Item = K>>(&mut self, items: I) {
        self.0.extend(items.into_iter().map(Ordered));
    }
}

impl<K: Order + Clone> FromIterator<K> for OrderedSet<K> {
    fn from_iter<I: IntoIterator<Item = K>>(items: I) -> Self {
        Self(items.into_iter().map(Ordered).collect())
    }
}

impl<K: Order + Clone> IntoIterator for OrderedSet<K> {
    type Item = K;
    type IntoIter =
        std::iter::Map<std::collections::btree_set::IntoIter<Ordered<K>>, fn(Ordered<K>) -> K>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter().map(|key| key.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loader::{
        DeclarationId, DeclarationKind, DeclarationOrdinal, GraphId, ModuleKey, Origin,
    };
    use std::sync::Arc;

    type ModuleRef = (Origin, String);
    type DeclarationRef = (
        GraphId,
        ModuleRef,
        usize,
        DeclarationKind,
        DeclarationOrdinal,
    );

    #[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
    enum DerivedTarget {
        Module(ModuleRef),
        Declaration(DeclarationRef),
    }

    fn module_ref(key: &ModuleKey) -> ModuleRef {
        (key.origin, key.path.clone())
    }

    fn declaration_ref(id: &DeclarationId) -> DeclarationRef {
        (
            id.context.clone(),
            module_ref(&id.module),
            id.start,
            id.kind,
            id.ordinal,
        )
    }

    fn target_ref(target: &Target) -> DerivedTarget {
        match target {
            Target::Module(key) => DerivedTarget::Module(module_ref(key)),
            Target::Declaration(id) => DerivedTarget::Declaration(declaration_ref(id)),
        }
    }

    fn modules() -> Vec<ModuleKey> {
        [Origin::Application, Origin::Standard]
            .into_iter()
            .flat_map(|origin| {
                ["", "a", "a/b", "b"].map(|path| ModuleKey {
                    origin,
                    path: path.to_string(),
                })
            })
            .collect()
    }

    fn declarations() -> Vec<DeclarationId> {
        let contexts = [GraphId(Arc::new(())), GraphId(Arc::new(()))];
        let mut ids = Vec::new();
        for context in &contexts {
            for module in modules().into_iter().step_by(3) {
                for (start, kind, ordinal) in [
                    (0, DeclarationKind::Record, 0),
                    (0, DeclarationKind::Function, 1),
                    (0, DeclarationKind::Function, 2),
                    (7, DeclarationKind::Record, 3),
                ] {
                    ids.push(DeclarationId {
                        context: context.clone(),
                        module: module.clone(),
                        start,
                        kind,
                        ordinal: DeclarationOrdinal(ordinal),
                    });
                }
            }
        }
        ids
    }

    fn targets() -> Vec<Target> {
        modules()
            .into_iter()
            .map(Target::Module)
            .chain(declarations().into_iter().map(Target::Declaration))
            .collect()
    }

    fn edges() -> Vec<RouteEdge> {
        let targets = targets();
        let mut edges = Vec::new();
        for module in modules().into_iter().step_by(3) {
            for name in ["", "x", "y"] {
                for target in targets.iter().step_by(5) {
                    edges.push(RouteEdge {
                        module: module.clone(),
                        name: name.to_string(),
                        target: target.clone(),
                    });
                }
            }
        }
        edges
    }

    #[test]
    fn a_target_orders_as_its_derived_order_did() {
        let targets = targets();
        for a in &targets {
            for b in &targets {
                assert_eq!(a.order(b, Seal), target_ref(a).cmp(&target_ref(b)));
            }
        }
    }

    #[test]
    fn a_route_edge_orders_as_its_derived_order_did() {
        let edges = edges();
        let derived = |edge: &RouteEdge| {
            (
                module_ref(&edge.module),
                edge.name.clone(),
                target_ref(&edge.target),
            )
        };
        for a in &edges {
            for b in &edges {
                assert_eq!(a.order(b, Seal), derived(a).cmp(&derived(b)));
            }
        }
    }

    #[test]
    fn an_optional_key_orders_as_its_derived_order_did() {
        let keys: Vec<Option<Target>> = std::iter::once(None)
            .chain(targets().into_iter().step_by(3).map(Some))
            .collect();
        let derived = |key: &Option<Target>| key.as_ref().map(target_ref);
        for a in &keys {
            for b in &keys {
                assert_eq!(a.order(b, Seal), derived(a).cmp(&derived(b)));
            }
        }
        let modules: Vec<Option<ModuleKey>> = std::iter::once(None)
            .chain(self::modules().into_iter().map(Some))
            .collect();
        let derived = |key: &Option<ModuleKey>| key.as_ref().map(module_ref);
        for a in &modules {
            for b in &modules {
                assert_eq!(a.order(b, Seal), derived(a).cmp(&derived(b)));
            }
        }
    }
}
