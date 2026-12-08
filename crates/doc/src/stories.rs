//! Persistent copy-on-write map of document stories (`Document::stories`) with cached
//! anchored-object flags and O(log N) structural diffing.
//!
//! Storing stories in a shallow sorted B-tree (`BRANCH_FACTOR = 64`) keeps `Document::clone`
//! O(1) and inserting/updating a story O(log N) instead of copying a flat `BTreeMap` of every
//! story on each command, while `Arc::ptr_eq` subtree skipping makes post-edit anchored-item
//! checks O(log N) in the number of stories.

use std::cmp::Ordering as CmpOrdering;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::anchored::has_items as story_has_anchored;
use crate::ids::StoryId;
use crate::story::Story;

const BRANCH_FACTOR: usize = 64;
const MERGE_THRESHOLD: usize = BRANCH_FACTOR / 2;

const ANCHORED_NO: u8 = 0;
const ANCHORED_YES: u8 = 1;
const ANCHORED_DIRTY: u8 = 2;

fn anchored_byte(st: &Story) -> u8 {
    if story_has_anchored(st) { ANCHORED_YES } else { ANCHORED_NO }
}

#[derive(Debug)]
enum Node {
    Leaf {
        entries: Vec<(StoryId, Arc<Story>)>,
        anchored: AtomicU8,
    },
    Branch {
        children: Vec<Arc<Node>>,
        /// Smallest key in each child (same length as `children`, sorted ascending).
        min_keys: Vec<StoryId>,
        /// Largest key in the entire subtree.
        max_key: StoryId,
        len: usize,
        height: u8,
        anchored: AtomicU8,
    },
}

impl Clone for Node {
    fn clone(&self) -> Self {
        match self {
            Node::Leaf { entries, anchored } => Node::Leaf { entries: entries.clone(), anchored: AtomicU8::new(anchored.load(Ordering::Relaxed)) },
            Node::Branch { children, min_keys, max_key, len, height, anchored } => Node::Branch {
                children: children.clone(),
                min_keys: min_keys.clone(),
                max_key: *max_key,
                len: *len,
                height: *height,
                anchored: AtomicU8::new(anchored.load(Ordering::Relaxed)),
            },
        }
    }
}

impl Node {
    fn leaf_one(id: StoryId, st: Arc<Story>, anch: u8) -> Self {
        Node::Leaf { entries: vec![(id, st)], anchored: AtomicU8::new(anch) }
    }

    fn leaf(entries: Vec<(StoryId, Arc<Story>)>) -> Self {
        Node::Leaf { entries, anchored: AtomicU8::new(ANCHORED_DIRTY) }
    }

    fn branch(children: Vec<Arc<Node>>, anchored: u8) -> Self {
        let min_keys: Vec<StoryId> = children.iter().map(|c| c.min_key()).collect();
        let max_key = children.last().map_or(StoryId(0), |c| c.max_key());
        let len: usize = children.iter().map(|c| c.len()).sum();
        let height = children.first().map_or(1, |c| c.height().saturating_add(1));
        Node::Branch { children, min_keys, max_key, len, height, anchored: AtomicU8::new(anchored) }
    }

    fn len(&self) -> usize {
        match self {
            Node::Leaf { entries, .. } => entries.len(),
            Node::Branch { len, .. } => *len,
        }
    }

    fn height(&self) -> u8 {
        match self {
            Node::Leaf { .. } => 0,
            Node::Branch { height, .. } => *height,
        }
    }

    fn min_key(&self) -> StoryId {
        match self {
            Node::Leaf { entries, .. } => entries.first().map_or(StoryId(0), |(k, _)| *k),
            Node::Branch { min_keys, .. } => min_keys.first().copied().unwrap_or(StoryId(0)),
        }
    }

    fn max_key(&self) -> StoryId {
        match self {
            Node::Leaf { entries, .. } => entries.last().map_or(StoryId(0), |(k, _)| *k),
            Node::Branch { max_key, .. } => *max_key,
        }
    }

    fn has_anchored(&self) -> bool {
        match self {
            Node::Leaf { entries, anchored } => {
                let cached = anchored.load(Ordering::Relaxed);
                if cached != ANCHORED_DIRTY {
                    return cached == ANCHORED_YES;
                }
                let yes = entries.iter().any(|(_, st)| story_has_anchored(st));
                anchored.store(if yes { ANCHORED_YES } else { ANCHORED_NO }, Ordering::Relaxed);
                yes
            }
            Node::Branch { children, anchored, .. } => {
                let cached = anchored.load(Ordering::Relaxed);
                if cached != ANCHORED_DIRTY {
                    return cached == ANCHORED_YES;
                }
                let yes = children.iter().any(|c| c.has_anchored());
                anchored.store(if yes { ANCHORED_YES } else { ANCHORED_NO }, Ordering::Relaxed);
                yes
            }
        }
    }

    fn mark_dirty(&self) {
        match self {
            Node::Leaf { anchored, .. } | Node::Branch { anchored, .. } => anchored.store(ANCHORED_DIRTY, Ordering::Relaxed),
        }
    }

    fn or_anchored(anchored: &AtomicU8, anch: u8) {
        if anch == ANCHORED_YES {
            let cur = anchored.load(Ordering::Relaxed);
            if cur != ANCHORED_DIRTY {
                anchored.store(ANCHORED_YES, Ordering::Relaxed);
            }
        }
    }

    fn child_index(min_keys: &[StoryId], id: StoryId) -> usize {
        match min_keys.binary_search(&id) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        }
    }

    fn get(&self, id: StoryId) -> Option<&Arc<Story>> {
        let mut cur = self;
        loop {
            match cur {
                Node::Leaf { entries, .. } => {
                    let i = entries.binary_search_by_key(&id, |(k, _)| *k).ok()?;
                    return entries.get(i).map(|(_, v)| v);
                }
                Node::Branch { children, min_keys, .. } => {
                    let ci = Self::child_index(min_keys, id);
                    cur = children.get(ci)?.as_ref();
                }
            }
        }
    }

    fn get_mut(&mut self, id: StoryId) -> Option<&mut Arc<Story>> {
        self.mark_dirty();
        match self {
            Node::Leaf { entries, .. } => {
                let i = entries.binary_search_by_key(&id, |(k, _)| *k).ok()?;
                entries.get_mut(i).map(|(_, v)| v)
            }
            Node::Branch { children, min_keys, .. } => {
                let ci = Self::child_index(min_keys, id);
                let ch = children.get_mut(ci)?;
                Arc::make_mut(ch).get_mut(id)
            }
        }
    }

    fn right_edge_full(node: &Arc<Node>) -> bool {
        match node.as_ref() {
            Node::Leaf { entries, .. } => entries.len() >= BRANCH_FACTOR,
            Node::Branch { children, .. } => children.len() >= BRANCH_FACTOR && children.last().is_some_and(Self::right_edge_full),
        }
    }

    /// Insert `(id, st)`. Returns `(previous_value, optional_right_split_of_same_height)`.
    fn insert(node: &mut Arc<Node>, id: StoryId, st: Arc<Story>, anch: u8) -> (Option<Arc<Story>>, Option<Arc<Node>>) {
        // Fast path for monotonically increasing StoryIds (the common case for `frame.create`):
        // when appending past `max_key` on a full right edge, allocate a fresh sibling without
        // cloning the full left subtree.
        if id > node.max_key() && Self::right_edge_full(node) {
            let mut split = Arc::new(Node::leaf_one(id, st, anch));
            for _ in 0..node.height() {
                split = Arc::new(Node::branch(vec![split], anch));
            }
            return (None, Some(split));
        }
        match Arc::make_mut(node) {
            Node::Leaf { entries, anchored } => Self::insert_leaf(entries, anchored, id, st, anch),
            Node::Branch { children, min_keys, max_key, len, anchored, .. } => {
                let ci = Self::child_index(min_keys, id);
                let (prev, split) = Self::insert(&mut children[ci], id, st, anch);
                if prev.is_none() {
                    *len += 1;
                }
                min_keys[ci] = children[ci].min_key();
                if id > *max_key {
                    *max_key = id;
                }
                if let Some(right_child) = split {
                    let right_min = right_child.min_key();
                    children.insert(ci + 1, right_child);
                    min_keys.insert(ci + 1, right_min);
                    if children.len() > BRANCH_FACTOR {
                        let right_children = children.split_off(BRANCH_FACTOR / 2);
                        let _ = min_keys.split_off(BRANCH_FACTOR / 2);
                        *len = children.iter().map(|c| c.len()).sum();
                        *max_key = children.last().map_or(StoryId(0), |c| c.max_key());
                        anchored.store(ANCHORED_DIRTY, Ordering::Relaxed);
                        return (prev, Some(Arc::new(Node::branch(right_children, ANCHORED_DIRTY))));
                    }
                }
                if prev.is_some() {
                    anchored.store(ANCHORED_DIRTY, Ordering::Relaxed);
                } else {
                    Self::or_anchored(anchored, anch);
                }
                (prev, None)
            }
        }
    }

    fn insert_leaf(
        entries: &mut Vec<(StoryId, Arc<Story>)>,
        anchored: &AtomicU8,
        id: StoryId,
        st: Arc<Story>,
        anch: u8,
    ) -> (Option<Arc<Story>>, Option<Arc<Node>>) {
        match entries.binary_search_by_key(&id, |(k, _)| *k) {
            Ok(i) => {
                let prev = std::mem::replace(&mut entries[i].1, st);
                anchored.store(ANCHORED_DIRTY, Ordering::Relaxed);
                (Some(prev), None)
            }
            Err(i) => {
                entries.insert(i, (id, st));
                if entries.len() <= BRANCH_FACTOR {
                    Self::or_anchored(anchored, anch);
                    (None, None)
                } else {
                    let right = entries.split_off(BRANCH_FACTOR / 2);
                    anchored.store(ANCHORED_DIRTY, Ordering::Relaxed);
                    (None, Some(Arc::new(Node::leaf(right))))
                }
            }
        }
    }

    fn remove(node: &mut Arc<Node>, id: StoryId) -> Option<Arc<Story>> {
        node.get(id)?;
        match Arc::make_mut(node) {
            Node::Leaf { entries, anchored } => {
                let i = entries.binary_search_by_key(&id, |(k, _)| *k).ok()?;
                anchored.store(ANCHORED_DIRTY, Ordering::Relaxed);
                Some(entries.remove(i).1)
            }
            Node::Branch { children, min_keys, max_key, len, anchored, .. } => {
                let ci = Self::child_index(min_keys, id);
                let removed = Self::remove(&mut children[ci], id)?;
                *len -= 1;
                anchored.store(ANCHORED_DIRTY, Ordering::Relaxed);
                if children[ci].len() == 0 {
                    children.remove(ci);
                    min_keys.remove(ci);
                } else {
                    min_keys[ci] = children[ci].min_key();
                    Self::try_merge_sibling(children, min_keys, ci);
                }
                *max_key = children.last().map_or(StoryId(0), |c| c.max_key());
                Some(removed)
            }
        }
    }

    fn try_merge_sibling(children: &mut Vec<Arc<Node>>, min_keys: &mut Vec<StoryId>, ci: usize) {
        let pair = if ci + 1 < children.len() {
            (ci, ci + 1)
        } else if ci > 0 {
            (ci - 1, ci)
        } else {
            return;
        };
        let can_merge = match (children[pair.0].as_ref(), children[pair.1].as_ref()) {
            (Node::Leaf { entries: a, .. }, Node::Leaf { entries: b, .. }) => a.len() + b.len() <= MERGE_THRESHOLD,
            (Node::Branch { children: a, .. }, Node::Branch { children: b, .. }) => a.len() + b.len() <= MERGE_THRESHOLD,
            _ => false,
        };
        if !can_merge {
            return;
        }
        let right = children.remove(pair.1);
        min_keys.remove(pair.1);
        match (Arc::make_mut(&mut children[pair.0]), right.as_ref()) {
            (Node::Leaf { entries: a, anchored }, Node::Leaf { entries: b, .. }) => {
                a.extend(b.iter().cloned());
                anchored.store(ANCHORED_DIRTY, Ordering::Relaxed);
            }
            (
                Node::Branch { children: a, min_keys: am, max_key: amax, len, anchored, .. },
                Node::Branch { children: b, min_keys: bm, max_key: bmax, len: blen, .. },
            ) => {
                a.extend(b.iter().cloned());
                am.extend(bm.iter().copied());
                *amax = *bmax;
                *len += *blen;
                anchored.store(ANCHORED_DIRTY, Ordering::Relaxed);
            }
            _ => {}
        }
        min_keys[pair.0] = children[pair.0].min_key();
    }
}

/// Ordered, copy-on-write map from [`StoryId`] to `Arc<Story>`.
#[derive(Clone, Default)]
pub struct StoryMap {
    root: Option<Arc<Node>>,
}

impl std::fmt::Debug for StoryMap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

impl StoryMap {
    pub const fn new() -> Self {
        Self { root: None }
    }

    pub fn len(&self) -> usize {
        self.root.as_deref().map_or(0, Node::len)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn clear(&mut self) {
        self.root = None;
    }

    /// Cached check whether any story in this map (footnotes and table cells included) holds
    /// anchored objects.
    pub fn has_anchored_items(&self) -> bool {
        self.root.as_deref().is_some_and(Node::has_anchored)
    }

    pub fn get(&self, id: &StoryId) -> Option<&Arc<Story>> {
        self.root.as_deref()?.get(*id)
    }

    pub fn get_mut(&mut self, id: &StoryId) -> Option<&mut Arc<Story>> {
        let root = self.root.as_mut()?;
        // Avoid cloning the path if the key is absent.
        root.get(*id)?;
        Arc::make_mut(root).get_mut(*id)
    }

    pub fn contains_key(&self, id: &StoryId) -> bool {
        self.get(id).is_some()
    }

    pub fn insert(&mut self, id: StoryId, story: Arc<Story>) -> Option<Arc<Story>> {
        let anch = anchored_byte(&story);
        match &mut self.root {
            None => {
                self.root = Some(Arc::new(Node::leaf_one(id, story, anch)));
                None
            }
            Some(root) => {
                let (prev, split) = Node::insert(root, id, story, anch);
                if let Some(right) = split {
                    let old = Arc::clone(root);
                    *root = Arc::new(Node::branch(vec![old, right], ANCHORED_DIRTY));
                }
                prev
            }
        }
    }

    pub fn remove(&mut self, id: &StoryId) -> Option<Arc<Story>> {
        let removed = self.root.as_mut().and_then(|r| Node::remove(r, *id))?;
        self.collapse_root();
        Some(removed)
    }

    pub fn retain(&mut self, mut f: impl FnMut(&StoryId, &mut Arc<Story>) -> bool) {
        if self.is_empty() {
            return;
        }
        let mut kept: Vec<(StoryId, Arc<Story>)> = Vec::with_capacity(self.len());
        for (id, st) in self.iter() {
            let mut owned = Arc::clone(st);
            if f(id, &mut owned) {
                kept.push((*id, owned));
            }
        }
        *self = Self::from_sorted_vec(kept);
    }

    pub fn iter(&self) -> Iter<'_> {
        let len = self.len();
        let mut stack = Vec::new();
        if let Some(root) = self.root.as_ref() {
            stack.push(std::slice::from_ref(root).iter());
        }
        Iter { stack, leaf: [].iter(), remaining: len }
    }

    pub fn iter_mut(&mut self) -> IterMut<'_> {
        let len = self.len();
        let mut stack = Vec::new();
        if let Some(root) = self.root.as_mut() {
            stack.push(std::slice::from_mut(root).iter_mut());
        }
        IterMut { stack, leaf: [].iter_mut(), remaining: len }
    }

    pub fn keys(&self) -> impl ExactSizeIterator<Item = &StoryId> {
        self.iter().map(|(k, _)| k)
    }

    pub fn values(&self) -> impl ExactSizeIterator<Item = &Arc<Story>> {
        self.iter().map(|(_, v)| v)
    }

    pub fn values_mut(&mut self) -> impl ExactSizeIterator<Item = &mut Arc<Story>> {
        self.iter_mut().map(|(_, v)| v)
    }

    /// Visit every story that differs between `self` and `other` (`Arc::ptr_eq` subtrees and
    /// entries are skipped in O(1)), stopping early when `f` returns `true`.
    pub fn any_diff(&self, other: &Self, mut f: impl FnMut(StoryId, Option<&Arc<Story>>, Option<&Arc<Story>>) -> bool) -> bool {
        enum Item<'a> {
            Node(&'a Arc<Node>),
            Entry(StoryId, &'a Arc<Story>),
        }
        fn push_expanded<'a>(stack: &mut Vec<Item<'a>>, node: &'a Arc<Node>) {
            match node.as_ref() {
                Node::Leaf { entries, .. } => {
                    for (k, v) in entries.iter().rev() {
                        stack.push(Item::Entry(*k, v));
                    }
                }
                Node::Branch { children, .. } => {
                    for ch in children.iter().rev() {
                        stack.push(Item::Node(ch));
                    }
                }
            }
        }
        let mut sa = Vec::new();
        let mut sb = Vec::new();
        if let Some(r) = &self.root {
            sa.push(Item::Node(r));
        }
        if let Some(r) = &other.root {
            sb.push(Item::Node(r));
        }
        loop {
            match (sa.pop(), sb.pop()) {
                (None, None) => return false,
                (Some(Item::Node(na)), Some(Item::Node(nb))) if Arc::ptr_eq(na, nb) => {}
                (Some(Item::Node(na)), Some(Item::Node(nb))) => {
                    if na.max_key() < nb.min_key() {
                        sb.push(Item::Node(nb));
                        push_expanded(&mut sa, na);
                    } else if nb.max_key() < na.min_key() {
                        sa.push(Item::Node(na));
                        push_expanded(&mut sb, nb);
                    } else if na.height() > nb.height() {
                        sb.push(Item::Node(nb));
                        push_expanded(&mut sa, na);
                    } else if nb.height() > na.height() {
                        sa.push(Item::Node(na));
                        push_expanded(&mut sb, nb);
                    } else {
                        push_expanded(&mut sa, na);
                        push_expanded(&mut sb, nb);
                    }
                }
                (Some(Item::Entry(ka, va)), Some(Item::Node(nb))) if ka < nb.min_key() => {
                    sb.push(Item::Node(nb));
                    if f(ka, Some(va), None) {
                        return true;
                    }
                }
                (Some(Item::Node(na)), Some(Item::Entry(kb, vb))) if kb < na.min_key() => {
                    sa.push(Item::Node(na));
                    if f(kb, None, Some(vb)) {
                        return true;
                    }
                }
                (Some(Item::Node(na)), b) => {
                    if let Some(b) = b {
                        sb.push(b);
                    }
                    push_expanded(&mut sa, na);
                }
                (a, Some(Item::Node(nb))) => {
                    if let Some(a) = a {
                        sa.push(a);
                    }
                    push_expanded(&mut sb, nb);
                }
                (Some(Item::Entry(ka, va)), Some(Item::Entry(kb, vb))) => match ka.cmp(&kb) {
                    CmpOrdering::Equal => {
                        if !Arc::ptr_eq(va, vb) && f(ka, Some(va), Some(vb)) {
                            return true;
                        }
                    }
                    CmpOrdering::Less => {
                        sb.push(Item::Entry(kb, vb));
                        if f(ka, Some(va), None) {
                            return true;
                        }
                    }
                    CmpOrdering::Greater => {
                        sa.push(Item::Entry(ka, va));
                        if f(kb, None, Some(vb)) {
                            return true;
                        }
                    }
                },
                (Some(Item::Entry(ka, va)), None) => {
                    if f(ka, Some(va), None) {
                        return true;
                    }
                }
                (None, Some(Item::Entry(kb, vb))) => {
                    if f(kb, None, Some(vb)) {
                        return true;
                    }
                }
            }
        }
    }

    fn from_sorted_vec(entries: Vec<(StoryId, Arc<Story>)>) -> Self {
        if entries.is_empty() {
            return Self::new();
        }
        let mut level: Vec<Arc<Node>> = Vec::with_capacity(entries.len().div_ceil(BRANCH_FACTOR));
        let mut iter = entries.into_iter();
        loop {
            let chunk: Vec<(StoryId, Arc<Story>)> = iter.by_ref().take(BRANCH_FACTOR).collect();
            if chunk.is_empty() {
                break;
            }
            level.push(Arc::new(Node::leaf(chunk)));
        }
        while level.len() > 1 {
            let mut next = Vec::with_capacity(level.len().div_ceil(BRANCH_FACTOR));
            let mut liter = level.into_iter();
            loop {
                let chunk: Vec<Arc<Node>> = liter.by_ref().take(BRANCH_FACTOR).collect();
                if chunk.is_empty() {
                    break;
                }
                next.push(Arc::new(Node::branch(chunk, ANCHORED_DIRTY)));
            }
            level = next;
        }
        Self { root: level.into_iter().next() }
    }

    fn collapse_root(&mut self) {
        loop {
            let action = match self.root.as_deref() {
                None => return,
                Some(n) if n.len() == 0 => {
                    self.root = None;
                    return;
                }
                Some(Node::Branch { children, .. }) if children.len() == 1 => children.first().cloned(),
                _ => return,
            };
            if let Some(only) = action {
                self.root = Some(only);
            } else {
                return;
            }
        }
    }
}

impl PartialEq for StoryMap {
    fn eq(&self, other: &Self) -> bool {
        match (&self.root, &other.root) {
            (None, None) => true,
            (Some(a), Some(b)) if Arc::ptr_eq(a, b) => true,
            (Some(a), Some(b)) if a.len() == b.len() => !self.any_diff(other, |_, va, vb| match (va, vb) {
                (Some(x), Some(y)) => x != y,
                _ => true,
            }),
            _ => false,
        }
    }
}

impl std::ops::Index<&StoryId> for StoryMap {
    type Output = Arc<Story>;

    fn index(&self, key: &StoryId) -> &Self::Output {
        if let Some(v) = self.get(key) {
            return v;
        }
        // Preserve `BTreeMap::index`'s missing-key contract without `panic!` / `unwrap`.
        static EMPTY: std::sync::LazyLock<std::collections::BTreeMap<StoryId, Arc<Story>>> =
            std::sync::LazyLock::new(std::collections::BTreeMap::new);
        &EMPTY[key]
    }
}

impl FromIterator<(StoryId, Arc<Story>)> for StoryMap {
    fn from_iter<I: IntoIterator<Item = (StoryId, Arc<Story>)>>(iter: I) -> Self {
        let map: std::collections::BTreeMap<StoryId, Arc<Story>> = iter.into_iter().collect();
        Self::from_sorted_vec(map.into_iter().collect())
    }
}

impl Extend<(StoryId, Arc<Story>)> for StoryMap {
    fn extend<I: IntoIterator<Item = (StoryId, Arc<Story>)>>(&mut self, iter: I) {
        for (k, v) in iter {
            self.insert(k, v);
        }
    }
}

pub struct Iter<'a> {
    stack: Vec<std::slice::Iter<'a, Arc<Node>>>,
    leaf: std::slice::Iter<'a, (StoryId, Arc<Story>)>,
    remaining: usize,
}

impl<'a> Iterator for Iter<'a> {
    type Item = (&'a StoryId, &'a Arc<Story>);

    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining == 0 {
            return None;
        }
        loop {
            if let Some((k, v)) = self.leaf.next() {
                self.remaining -= 1;
                return Some((k, v));
            }
            let next_node = loop {
                let top = self.stack.last_mut()?;
                if let Some(node) = top.next() {
                    break node;
                }
                self.stack.pop();
            };
            match next_node.as_ref() {
                Node::Leaf { entries, .. } => self.leaf = entries.iter(),
                Node::Branch { children, .. } => self.stack.push(children.iter()),
            }
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}

impl ExactSizeIterator for Iter<'_> {
    fn len(&self) -> usize {
        self.remaining
    }
}

pub struct IterMut<'a> {
    stack: Vec<std::slice::IterMut<'a, Arc<Node>>>,
    leaf: std::slice::IterMut<'a, (StoryId, Arc<Story>)>,
    remaining: usize,
}

impl<'a> Iterator for IterMut<'a> {
    type Item = (&'a StoryId, &'a mut Arc<Story>);

    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining == 0 {
            return None;
        }
        loop {
            if let Some((k, v)) = self.leaf.next() {
                self.remaining -= 1;
                return Some((k, v));
            }
            let next_node = loop {
                let top = self.stack.last_mut()?;
                if let Some(node) = top.next() {
                    break node;
                }
                self.stack.pop();
            };
            match Arc::make_mut(next_node) {
                Node::Leaf { entries, anchored } => {
                    anchored.store(ANCHORED_DIRTY, Ordering::Relaxed);
                    self.leaf = entries.iter_mut();
                }
                Node::Branch { children, anchored, .. } => {
                    anchored.store(ANCHORED_DIRTY, Ordering::Relaxed);
                    self.stack.push(children.iter_mut());
                }
            }
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}

impl ExactSizeIterator for IterMut<'_> {
    fn len(&self) -> usize {
        self.remaining
    }
}

impl<'a> IntoIterator for &'a StoryMap {
    type Item = (&'a StoryId, &'a Arc<Story>);
    type IntoIter = Iter<'a>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a> IntoIterator for &'a mut StoryMap {
    type Item = (&'a StoryId, &'a mut Arc<Story>);
    type IntoIter = IterMut<'a>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

impl IntoIterator for StoryMap {
    type Item = (StoryId, Arc<Story>);
    type IntoIter = std::vec::IntoIter<(StoryId, Arc<Story>)>;

    fn into_iter(self) -> Self::IntoIter {
        let v: Vec<(StoryId, Arc<Story>)> = self.iter().map(|(k, v)| (*k, Arc::clone(v))).collect();
        v.into_iter()
    }
}

impl Serialize for StoryMap {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(self.iter())
    }
}

impl<'de> Deserialize<'de> for StoryMap {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct StoryMapVisitor;
        impl<'de> Visitor<'de> for StoryMapVisitor {
            type Value = StoryMap;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a map of story ids to stories")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut sorted = std::collections::BTreeMap::new();
                while let Some((k, v)) = map.next_entry::<StoryId, Arc<Story>>()? {
                    sorted.insert(k, v);
                }
                Ok(StoryMap::from_sorted_vec(sorted.into_iter().collect()))
            }
        }
        deserializer.deserialize_map(StoryMapVisitor)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::story::ParaFormat;

    fn mk(id: u64, text: &str) -> Arc<Story> {
        Arc::new(Story::with_text(StoryId(id), text, ParaFormat::default()))
    }

    #[test]
    fn matches_btreemap_across_inserts_updates_removes_and_diffs() {
        let mut map = StoryMap::new();
        let mut model: BTreeMap<StoryId, Arc<Story>> = BTreeMap::new();
        let mut snaps = Vec::new();

        // Cross 3 tree levels (> 64*64 = 4,096 stories).
        for i in 1..=4200u64 {
            let sid = StoryId(i * 2);
            let st = mk(sid.0, "hi");
            assert!(map.insert(sid, Arc::clone(&st)).is_none());
            model.insert(sid, st);
            if i == 64 || i == 4096 {
                snaps.push((map.clone(), model.clone()));
            }
        }
        // Out-of-order inserts into the middle and front.
        for id in [1u64, 5, 129, 2001, 8399] {
            let sid = StoryId(id);
            let st = mk(id, "mid");
            assert!(map.insert(sid, Arc::clone(&st)).is_none());
            model.insert(sid, st);
        }
        let before_edit = map.clone();
        // Update one story and remove another, then check diff visits only changed keys.
        let edited_id = StoryId(2000);
        let removed_id = StoryId(128);
        let added_id = StoryId(99999);
        assert!(map.insert(edited_id, mk(edited_id.0, "changed")).is_some());
        model.insert(edited_id, mk(edited_id.0, "changed"));
        assert!(map.remove(&removed_id).is_some());
        model.remove(&removed_id);
        map.insert(added_id, mk(added_id.0, "new"));
        model.insert(added_id, mk(added_id.0, "new"));

        let mut diffs = Vec::new();
        map.any_diff(&before_edit, |id, a, b| {
            diffs.push((id, a.is_some(), b.is_some()));
            false
        });
        assert_eq!(diffs, vec![(removed_id, false, true), (edited_id, true, true), (added_id, true, false)]);

        assert_eq!(map.len(), model.len());
        assert_eq!(map.keys().copied().collect::<Vec<_>>(), model.keys().copied().collect::<Vec<_>>());
        for (k, v) in &model {
            assert_eq!(map.get(k).map(|s| s.text.as_str()), Some(v.text.as_str()));
        }
        for (snap, expected) in snaps {
            assert_eq!(snap.len(), expected.len());
            assert_eq!(snap.keys().copied().collect::<Vec<_>>(), expected.keys().copied().collect::<Vec<_>>());
        }
    }

    #[test]
    fn json_roundtrip_matches_btreemap_wire_format() {
        let mut model: BTreeMap<StoryId, Arc<Story>> = BTreeMap::new();
        let mut map = StoryMap::new();
        for i in 1..=80u64 {
            let st = mk(i, "story");
            model.insert(StoryId(i), Arc::clone(&st));
            map.insert(StoryId(i), st);
        }
        let a = serde_json::to_string(&map).unwrap();
        let b = serde_json::to_string(&model).unwrap();
        assert_eq!(a, b);
        let back: StoryMap = serde_json::from_str(&a).unwrap();
        assert_eq!(back, map);
    }

    #[test]
    fn cached_anchored_flag_tracks_insert_mutate_and_remove() {
        use designcraft_geom::{Rect, shapes};

        use crate::anchored::{AnchorPosition, AnchoredObject};
        use crate::ids::{ItemId, LayerId};
        use crate::item::{Item, Shape};

        let mut map = StoryMap::new();
        for i in 1..=150u64 {
            map.insert(StoryId(i), mk(i, "plain"));
        }
        assert!(!map.has_anchored_items());

        let item = Item::new(ItemId(999), LayerId(1), Shape::Rectangle, shapes::rectangle(Rect::new(0.0, 0.0, 10.0, 10.0)));
        Arc::make_mut(map.get_mut(&StoryId(120)).unwrap()).insert_object(0, AnchoredObject::new(item, AnchorPosition::Inline { y_offset: 0.0 }));
        assert!(map.has_anchored_items());

        map.remove(&StoryId(120));
        assert!(!map.has_anchored_items());
    }

    #[test]
    fn debug_output_ignores_internal_cache_state() {
        let mut populated = StoryMap::new();
        let mut dirty = StoryMap::new();
        for i in 1..=80u64 {
            let st = mk(i, "story");
            populated.insert(StoryId(i), Arc::clone(&st));
            dirty.insert(StoryId(i), st);
        }
        let _ = populated.has_anchored_items();
        assert_eq!(populated, dirty);
        assert_eq!(format!("{populated:?}"), format!("{dirty:?}"));
    }
}
