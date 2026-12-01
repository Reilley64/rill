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
