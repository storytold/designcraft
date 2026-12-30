//! Persistent copy-on-write item list for spreads (`Spread::items`) with cached subtree flags.
//!
//! Documents are `Arc`-shared across undo snapshots, render threads and recovery checkpoints.
//! Storing a spread's items in a shallow B-tree (`BRANCH_FACTOR = 64`) keeps cloning O(1) and
//! appending/editing O(log N) instead of copying a flat `Vec<Arc<Item>>` on every command, while
//! per-node summary flags let post-edit passes skip spreads and subtrees that hold no flex
//! containers, alpha-channel wraps, live captions or auto-size text frames.

use std::ops::{Index, IndexMut};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use serde::de::{SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::item::{AutoSize, Item};

/// Maximum items per leaf and maximum children per branch node.
const BRANCH_FACTOR: usize = 64;
/// Minimum combined size for merging two adjacent sibling nodes on removal.
const MERGE_THRESHOLD: usize = BRANCH_FACTOR / 2;
/// Sentinel stored in `Node::flags` when a node was mutably borrowed and needs recomputation.
const DIRTY: u8 = 1 << 7;

/// Bit flags summarizing rare item features across an [`ItemList`] subtree.
pub struct ItemFlags;

impl ItemFlags {
    /// Item is a Flex Layout container or contains one in a group.
    pub const FLEX: u8 = 1 << 0;
    /// Item (or a descendant) is a graphic with a contour text wrap that follows an outline read
    /// from the image (Alpha Channel, Detect Edges, Image Path).
    pub const ALPHA_WRAP: u8 = 1 << 1;
    /// Item (or a descendant) is a live caption frame.
    pub const LIVE_CAPTION: u8 = 1 << 2;
    /// Item (or a descendant) is a text frame with Auto-Size enabled.
    pub const AUTO_SIZE: u8 = 1 << 3;
    /// Union of all defined feature bits.
    pub const ALL: u8 = Self::FLEX | Self::ALPHA_WRAP | Self::LIVE_CAPTION | Self::AUTO_SIZE;
}

fn item_own_flags(it: &Item) -> u8 {
    let mut f = 0u8;
    if it.flex.is_some() {
        f |= ItemFlags::FLEX;
    }
    if let Some(g) = it.graphic()
        && (it.wrap.traced().is_some() || g.wrap.traced().is_some())
    {
        f |= ItemFlags::ALPHA_WRAP;
    }
    if it.live_caption.is_some() {
        f |= ItemFlags::LIVE_CAPTION;
    }
    if let Some(tf) = it.text_frame()
        && tf.options.auto_size != AutoSize::Off
    {
        f |= ItemFlags::AUTO_SIZE;
    }
    f
}

/// Feature flags for `root` and all descendants nested inside groups.
pub fn item_flags(root: &Item) -> u8 {
    let mut flags = item_own_flags(root);
    let kids = root.children();
    if kids.is_empty() || flags == ItemFlags::ALL {
        return flags;
    }
    let mut stack: Vec<&Item> = kids.iter().map(Arc::as_ref).collect();
    while let Some(it) = stack.pop() {
        flags |= item_own_flags(it);
        if flags == ItemFlags::ALL {
            return flags;
        }
        let nested = it.children();
        if !nested.is_empty() {
            stack.extend(nested.iter().map(Arc::as_ref));
        }
    }
    flags
}

#[derive(Debug)]
enum Node {
    Leaf { items: Vec<Arc<Item>>, flags: AtomicU8 },
    Branch { children: Vec<Arc<Node>>, len: usize, flags: AtomicU8 },
}

impl Clone for Node {
    fn clone(&self) -> Self {
        match self {
            Node::Leaf { items, flags } => Node::Leaf { items: items.clone(), flags: AtomicU8::new(flags.load(Ordering::Relaxed)) },
            Node::Branch { children, len, flags } => {
                Node::Branch { children: children.clone(), len: *len, flags: AtomicU8::new(flags.load(Ordering::Relaxed)) }
            }
        }
    }
}

impl Node {
    fn leaf_one(item: Arc<Item>, f: u8) -> Self {
        Node::Leaf { items: vec![item], flags: AtomicU8::new(f) }
    }

    fn leaf(items: Vec<Arc<Item>>) -> Self {
        Node::Leaf { items, flags: AtomicU8::new(DIRTY) }
    }

    fn branch(children: Vec<Arc<Node>>, len: usize, f: u8) -> Self {
        Node::Branch { children, len, flags: AtomicU8::new(f) }
    }

    fn len(&self) -> usize {
        match self {
            Node::Leaf { items, .. } => items.len(),
            Node::Branch { len, .. } => *len,
        }
    }

    fn flags(&self) -> u8 {
        match self {
            Node::Leaf { items, flags } => {
                let cached = flags.load(Ordering::Relaxed);
                if cached != DIRTY {
                    return cached;
                }
                let computed = items.iter().fold(0u8, |acc, it| acc | item_flags(it));
                flags.store(computed, Ordering::Relaxed);
                computed
            }
            Node::Branch { children, flags, .. } => {
                let cached = flags.load(Ordering::Relaxed);
                if cached != DIRTY {
                    return cached;
                }
                let computed = children.iter().fold(0u8, |acc, ch| acc | ch.flags());
                flags.store(computed, Ordering::Relaxed);
                computed
            }
        }
    }

    fn or_flag(flags: &AtomicU8, f: u8) {
        let cur = flags.load(Ordering::Relaxed);
        if cur != DIRTY {
            flags.store(cur | f, Ordering::Relaxed);
        }
    }

    fn mark_dirty(&self) {
        match self {
            Node::Leaf { flags, .. } | Node::Branch { flags, .. } => flags.store(DIRTY, Ordering::Relaxed),
        }
    }

    fn get(&self, mut index: usize) -> Option<&Arc<Item>> {
        let mut cur = self;
        loop {
            match cur {
                Node::Leaf { items, .. } => return items.get(index),
                Node::Branch { children, .. } => {
                    let mut next = None;
                    for ch in children {
                        let clen = ch.len();
                        if index < clen {
                            next = Some(ch.as_ref());
                            break;
                        }
                        index -= clen;
                    }
                    cur = next?;
                }
            }
        }
    }

    fn get_mut(&mut self, mut index: usize) -> Option<&mut Arc<Item>> {
        self.mark_dirty();
        match self {
            Node::Leaf { items, .. } => items.get_mut(index),
            Node::Branch { children, .. } => {
                for ch in children.iter_mut() {
                    let clen = ch.len();
                    if index < clen {
                        return Arc::make_mut(ch).get_mut(index);
                    }
                    index -= clen;
                }
                None
            }
        }
    }

    fn first(&self) -> Option<&Arc<Item>> {
        let mut cur = self;
        loop {
            match cur {
                Node::Leaf { items, .. } => return items.first(),
                Node::Branch { children, .. } => cur = children.first()?.as_ref(),
            }
        }
    }

    fn first_mut(&mut self) -> Option<&mut Arc<Item>> {
        self.mark_dirty();
        match self {
            Node::Leaf { items, .. } => items.first_mut(),
            Node::Branch { children, .. } => Arc::make_mut(children.first_mut()?).first_mut(),
        }
    }

    fn last(&self) -> Option<&Arc<Item>> {
        let mut cur = self;
        loop {
            match cur {
                Node::Leaf { items, .. } => return items.last(),
                Node::Branch { children, .. } => cur = children.last()?.as_ref(),
            }
        }
    }

    fn last_mut(&mut self) -> Option<&mut Arc<Item>> {
        self.mark_dirty();
        match self {
            Node::Leaf { items, .. } => items.last_mut(),
            Node::Branch { children, .. } => Arc::make_mut(children.last_mut()?).last_mut(),
        }
    }

    /// Append `item` to the right edge of `node`. If the right edge is full, leaves `node`
    /// untouched and returns a new sibling subtree of the same height holding `[item]`.
    fn push(node: &mut Arc<Node>, item: Arc<Item>, f: u8) -> Option<Arc<Node>> {
        match node.as_ref() {
            Node::Leaf { items, .. } if items.len() >= BRANCH_FACTOR => {
                return Some(Arc::new(Node::leaf_one(item, f)));
            }
            Node::Branch { children, .. } if children.len() >= BRANCH_FACTOR && children.last().is_some_and(Node::right_edge_full) => {
                let mut split = Arc::new(Node::leaf_one(item, f));
                for _ in 0..node.height() {
                    split = Arc::new(Node::branch(vec![split], 1, f));
                }
                return Some(split);
            }
            _ => {}
        }
        match Arc::make_mut(node) {
            Node::Leaf { items, flags } => {
                items.push(item);
                Self::or_flag(flags, f);
                None
            }
            Node::Branch { children, len, flags } => {
                let split = children.last_mut().and_then(|last| Self::push(last, item, f));
                *len += 1;
                Self::or_flag(flags, f);
                if let Some(right) = split {
                    children.push(right);
                }
                None
            }
        }
    }

    fn right_edge_full(node: &Arc<Node>) -> bool {
        match node.as_ref() {
            Node::Leaf { items, .. } => items.len() >= BRANCH_FACTOR,
            Node::Branch { children, .. } => children.len() >= BRANCH_FACTOR && children.last().is_some_and(Self::right_edge_full),
        }
    }

    fn height(&self) -> usize {
        let mut h = 0;
        let mut cur = self;
        while let Node::Branch { children, .. } = cur {
            h += 1;
            let Some(first) = children.first() else { break };
            cur = first.as_ref();
        }
        h
    }

    /// Insert `item` at `index < node.len()`. Returns a right sibling of the same height if split.
    fn insert(node: &mut Arc<Node>, mut index: usize, item: Arc<Item>, f: u8) -> Option<Arc<Node>> {
        match Arc::make_mut(node) {
            Node::Leaf { items, flags } => {
                let at = index.min(items.len());
                items.insert(at, item);
                if items.len() <= BRANCH_FACTOR {
                    Self::or_flag(flags, f);
                    None
                } else {
                    let right = items.split_off(BRANCH_FACTOR / 2);
                    flags.store(DIRTY, Ordering::Relaxed);
                    Some(Arc::new(Node::leaf(right)))
                }
            }
            Node::Branch { children, len, flags } => {
                let mut target = children.len().saturating_sub(1);
                for (i, ch) in children.iter().enumerate() {
                    let clen = ch.len();
                    if index < clen {
                        target = i;
                        break;
                    }
                    index -= clen;
                }
                let split = Self::insert(&mut children[target], index, item, f);
                *len += 1;
                if let Some(right_child) = split {
                    children.insert(target + 1, right_child);
                    if children.len() > BRANCH_FACTOR {
                        let right_children = children.split_off(BRANCH_FACTOR / 2);
                        let right_len: usize = right_children.iter().map(|c| c.len()).sum();
                        *len -= right_len;
                        flags.store(DIRTY, Ordering::Relaxed);
                        return Some(Arc::new(Node::branch(right_children, right_len, DIRTY)));
                    }
                    flags.store(DIRTY, Ordering::Relaxed);
                } else {
                    Self::or_flag(flags, f);
                }
                None
            }
        }
    }

    /// Remove the item at `index < node.len()`.
    fn remove(node: &mut Arc<Node>, mut index: usize) -> Option<Arc<Item>> {
        match Arc::make_mut(node) {
            Node::Leaf { items, flags } => {
                if index >= items.len() {
                    return None;
                }
                flags.store(DIRTY, Ordering::Relaxed);
                Some(items.remove(index))
            }
            Node::Branch { children, len, flags } => {
                let mut target = None;
                for (i, ch) in children.iter().enumerate() {
                    let clen = ch.len();
                    if index < clen {
                        target = Some(i);
                        break;
                    }
                    index -= clen;
                }
                let ci = target?;
                let removed = Self::remove(&mut children[ci], index)?;
                *len -= 1;
                flags.store(DIRTY, Ordering::Relaxed);
                if children[ci].len() == 0 {
                    children.remove(ci);
                } else {
                    Self::try_merge_sibling(children, ci);
                }
                Some(removed)
            }
        }
    }

    fn try_merge_sibling(children: &mut Vec<Arc<Node>>, ci: usize) {
        let pair = if ci + 1 < children.len() {
            (ci, ci + 1)
        } else if ci > 0 {
            (ci - 1, ci)
        } else {
            return;
        };
        let can_merge = match (children[pair.0].as_ref(), children[pair.1].as_ref()) {
            (Node::Leaf { items: a, .. }, Node::Leaf { items: b, .. }) => a.len() + b.len() <= MERGE_THRESHOLD,
            (Node::Branch { children: a, .. }, Node::Branch { children: b, .. }) => a.len() + b.len() <= MERGE_THRESHOLD,
            _ => false,
        };
        if !can_merge {
            return;
        }
        let right = children.remove(pair.1);
        match (Arc::make_mut(&mut children[pair.0]), right.as_ref()) {
            (Node::Leaf { items: a, flags }, Node::Leaf { items: b, .. }) => {
                a.extend(b.iter().cloned());
                flags.store(DIRTY, Ordering::Relaxed);
            }
            (Node::Branch { children: a, len, flags }, Node::Branch { children: b, len: blen, .. }) => {
                a.extend(b.iter().cloned());
                *len += *blen;
                flags.store(DIRTY, Ordering::Relaxed);
            }
            _ => {}
        }
    }

    fn truncate(node: &mut Arc<Node>, mut keep: usize) {
        if keep >= node.len() {
            return;
        }
        match Arc::make_mut(node) {
            Node::Leaf { items, flags } => {
                items.truncate(keep);
                flags.store(DIRTY, Ordering::Relaxed);
            }
            Node::Branch { children, len, flags } => {
                *len = keep;
                flags.store(DIRTY, Ordering::Relaxed);
                let mut cut = children.len();
                for (i, ch) in children.iter_mut().enumerate() {
                    let clen = ch.len();
                    if keep <= clen {
                        if keep < clen {
                            Self::truncate(ch, keep);
                        }
                        cut = if keep == 0 { i } else { i + 1 };
                        break;
                    }
                    keep -= clen;
                }
                children.truncate(cut);
            }
        }
    }

    fn for_each_with_flag(&self, mask: u8, f: &mut impl FnMut(&Arc<Item>)) {
        if (self.flags() & mask) == 0 {
            return;
        }
        match self {
            Node::Leaf { items, .. } => {
                for it in items {
                    if (item_flags(it) & mask) != 0 {
                        f(it);
                    }
                }
            }
            Node::Branch { children, .. } => {
                for ch in children {
                    ch.for_each_with_flag(mask, f);
                }
            }
        }
    }

    fn for_each_mut_with_flag(node: &mut Arc<Node>, mask: u8, f: &mut impl FnMut(&mut Arc<Item>)) {
        if (node.flags() & mask) == 0 {
            return;
        }
        match Arc::make_mut(node) {
            Node::Leaf { items, flags } => {
                let mut touched = false;
                for it in items.iter_mut() {
                    if (item_flags(it) & mask) != 0 {
                        f(it);
                        touched = true;
                    }
                }
                if touched {
                    flags.store(DIRTY, Ordering::Relaxed);
                }
            }
            Node::Branch { children, flags, .. } => {
                for ch in children.iter_mut() {
                    Self::for_each_mut_with_flag(ch, mask, f);
                }
                flags.store(DIRTY, Ordering::Relaxed);
            }
        }
    }

    fn index_ref(&self, mut index: usize) -> &Arc<Item> {
        let mut cur = self;
        loop {
            match cur {
                Node::Leaf { items, .. } => return &items[index],
                Node::Branch { children, .. } => {
                    let mut chosen = children.len();
                    for (i, ch) in children.iter().enumerate() {
                        let clen = ch.len();
                        if index < clen {
                            chosen = i;
                            break;
                        }
                        index -= clen;
                    }
                    cur = &children[chosen];
                }
            }
        }
    }

    fn index_mut_ref(&mut self, mut index: usize) -> &mut Arc<Item> {
        self.mark_dirty();
        match self {
            Node::Leaf { items, .. } => &mut items[index],
            Node::Branch { children, .. } => {
                let mut chosen = children.len();
                for (i, ch) in children.iter().enumerate() {
                    let clen = ch.len();
                    if index < clen {
                        chosen = i;
                        break;
                    }
                    index -= clen;
                }
                Arc::make_mut(&mut children[chosen]).index_mut_ref(index)
            }
        }
    }
}

/// Ordered, copy-on-write list of top-level spread items (`Arc<Item>`).
#[derive(Clone, Default)]
pub struct ItemList {
    root: Option<Arc<Node>>,
}

impl std::fmt::Debug for ItemList {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

impl ItemList {
    pub const fn new() -> Self {
        Self { root: None }
    }

    pub fn len(&self) -> usize {
        self.root.as_deref().map_or(0, Node::len)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Cached union of [`ItemFlags`] across every item (and group descendant) in the list.
    pub fn flags(&self) -> u8 {
        self.root.as_deref().map_or(0, Node::flags)
    }

    /// Whether any item (or group descendant) in the list matches at least one bit in `mask`.
    pub fn has_any(&self, mask: u8) -> bool {
        (self.flags() & mask) != 0
    }

    pub fn get(&self, index: usize) -> Option<&Arc<Item>> {
        self.root.as_deref()?.get(index)
    }

    pub fn get_mut(&mut self, index: usize) -> Option<&mut Arc<Item>> {
        let root = self.root.as_mut()?;
        if index >= root.len() {
            return None;
        }
        Arc::make_mut(root).get_mut(index)
    }

    pub fn first(&self) -> Option<&Arc<Item>> {
        self.root.as_deref()?.first()
    }

    pub fn first_mut(&mut self) -> Option<&mut Arc<Item>> {
        let root = self.root.as_mut()?;
        Arc::make_mut(root).first_mut()
    }

    pub fn last(&self) -> Option<&Arc<Item>> {
        self.root.as_deref()?.last()
    }

    pub fn last_mut(&mut self) -> Option<&mut Arc<Item>> {
        let root = self.root.as_mut()?;
        Arc::make_mut(root).last_mut()
    }

    pub fn push(&mut self, item: Arc<Item>) {
        let f = item_flags(&item);
        match &mut self.root {
            None => self.root = Some(Arc::new(Node::leaf_one(item, f))),
            Some(root) => {
                if let Some(right) = Node::push(root, item, f) {
                    let len = root.len() + right.len();
                    let old_flags = root.flags();
                    let old = Arc::clone(root);
                    *root = Arc::new(Node::branch(vec![old, right], len, old_flags | f));
                }
            }
        }
    }

    pub fn pop(&mut self) -> Option<Arc<Item>> {
        let last = self.len().checked_sub(1)?;
        let out = self.root.as_mut().and_then(|r| Node::remove(r, last))?;
        self.collapse_root();
        Some(out)
    }

    pub fn insert(&mut self, index: usize, item: Arc<Item>) {
        if index >= self.len() {
            self.push(item);
            return;
        }
        let f = item_flags(&item);
        if let Some(root) = &mut self.root
            && let Some(right) = Node::insert(root, index, item, f)
        {
            let len = root.len() + right.len();
            let old = Arc::clone(root);
            *root = Arc::new(Node::branch(vec![old, right], len, DIRTY));
        }
    }

    pub fn remove(&mut self, index: usize) -> Arc<Item> {
        if let Some(root) = &mut self.root
            && let Some(removed) = Node::remove(root, index)
        {
            self.collapse_root();
            return removed;
        }
        // Preserve `Vec::remove`'s out-of-bounds contract without `panic!` / `unwrap`.
        Vec::<Arc<Item>>::new().remove(index)
    }

    pub fn clear(&mut self) {
        self.root = None;
    }

    pub fn truncate(&mut self, len: usize) {
        if len >= self.len() {
            return;
        }
        if len == 0 {
            self.root = None;
            return;
        }
        if let Some(root) = &mut self.root {
            Node::truncate(root, len);
            self.collapse_root();
        }
    }

    pub fn retain(&mut self, mut f: impl FnMut(&Arc<Item>) -> bool) {
        if self.is_empty() {
            return;
        }
        let mut kept: Vec<Arc<Item>> = Vec::with_capacity(self.len());
        let mut dropped = false;
        for it in self.iter() {
            if f(it) {
                kept.push(Arc::clone(it));
            } else {
                dropped = true;
            }
        }
        if dropped {
            *self = Self::from_vec(kept);
        }
    }

    pub fn swap(&mut self, a: usize, b: usize) {
        let len = self.len();
        if a >= len || b >= len {
            Vec::<()>::new().swap(a, b);
            return;
        }
        if a == b {
            return;
        }
        let item_a = self.get(a).cloned();
        let item_b = self.get(b).cloned();
        if let (Some(ia), Some(ib)) = (item_a, item_b) {
            if let Some(slot) = self.get_mut(a) {
                *slot = ib;
            }
            if let Some(slot) = self.get_mut(b) {
                *slot = ia;
            }
        }
    }

    pub fn iter(&self) -> Iter<'_> {
        let len = self.len();
        let mut front_stack = Vec::new();
        let mut back_stack = Vec::new();
        if let Some(root) = self.root.as_ref() {
            front_stack.push(std::slice::from_ref(root).iter());
            back_stack.push(std::slice::from_ref(root).iter());
        }
        Iter { front_stack, front_leaf: [].iter(), back_stack, back_leaf: [].iter(), remaining: len }
    }

    pub fn iter_mut(&mut self) -> IterMut<'_> {
        let len = self.len();
        let mut stack = Vec::new();
        if let Some(root) = self.root.as_mut() {
            stack.push(std::slice::from_mut(root).iter_mut());
        }
        IterMut { stack, leaf: [].iter_mut(), remaining: len }
    }

    /// Visit every top-level item whose subtree matches at least one bit in `mask`, skipping
    /// entire branches that carry none of those bits.
    pub fn for_each_with_flag(&self, mask: u8, mut f: impl FnMut(&Arc<Item>)) {
        if let Some(root) = &self.root {
            root.for_each_with_flag(mask, &mut f);
        }
    }

    /// Mutably visit every top-level item whose subtree matches at least one bit in `mask`,
    /// cloning only nodes on matching paths.
    pub fn for_each_mut_with_flag(&mut self, mask: u8, mut f: impl FnMut(&mut Arc<Item>)) {
        if let Some(root) = &mut self.root {
            Node::for_each_mut_with_flag(root, mask, &mut f);
        }
    }

    /// Build a packed tree bottom-up from `items` in O(N) time.
    pub fn from_vec(items: Vec<Arc<Item>>) -> Self {
        if items.is_empty() {
            return Self::new();
        }
        let mut level: Vec<Arc<Node>> = Vec::with_capacity(items.len().div_ceil(BRANCH_FACTOR));
        let mut iter = items.into_iter();
        loop {
            let chunk: Vec<Arc<Item>> = iter.by_ref().take(BRANCH_FACTOR).collect();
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
                let len: usize = chunk.iter().map(|c| c.len()).sum();
                next.push(Arc::new(Node::branch(chunk, len, DIRTY)));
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

impl PartialEq for ItemList {
    fn eq(&self, other: &Self) -> bool {
        match (&self.root, &other.root) {
            (None, None) => true,
            (Some(a), Some(b)) if Arc::ptr_eq(a, b) => true,
            (Some(a), Some(b)) if a.len() == b.len() => self.iter().zip(other.iter()).all(|(x, y)| Arc::ptr_eq(x, y) || x == y),
            _ => false,
        }
    }
}

impl Index<usize> for ItemList {
    type Output = Arc<Item>;

    fn index(&self, index: usize) -> &Self::Output {
        match self.root.as_deref() {
            Some(root) => root.index_ref(index),
            None => {
                let empty: &[Arc<Item>] = &[];
                &empty[index]
            }
        }
    }
}

impl IndexMut<usize> for ItemList {
    fn index_mut(&mut self, index: usize) -> &mut Self::Output {
        match self.root.as_mut() {
            Some(root) => Arc::make_mut(root).index_mut_ref(index),
            None => {
                let empty: &mut [Arc<Item>] = &mut [];
                &mut empty[index]
            }
        }
    }
}

impl From<Vec<Arc<Item>>> for ItemList {
    fn from(items: Vec<Arc<Item>>) -> Self {
        Self::from_vec(items)
    }
}

impl FromIterator<Arc<Item>> for ItemList {
    fn from_iter<I: IntoIterator<Item = Arc<Item>>>(iter: I) -> Self {
        Self::from_vec(iter.into_iter().collect())
    }
}

impl Extend<Arc<Item>> for ItemList {
    fn extend<I: IntoIterator<Item = Arc<Item>>>(&mut self, iter: I) {
        for it in iter {
            self.push(it);
        }
    }
}

pub struct Iter<'a> {
    front_stack: Vec<std::slice::Iter<'a, Arc<Node>>>,
    front_leaf: std::slice::Iter<'a, Arc<Item>>,
    back_stack: Vec<std::slice::Iter<'a, Arc<Node>>>,
    back_leaf: std::slice::Iter<'a, Arc<Item>>,
    remaining: usize,
}

impl<'a> Iterator for Iter<'a> {
    type Item = &'a Arc<Item>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining == 0 {
            return None;
        }
        loop {
            if let Some(it) = self.front_leaf.next() {
                self.remaining -= 1;
                return Some(it);
            }
            let next_node = loop {
                let top = self.front_stack.last_mut()?;
                if let Some(node) = top.next() {
                    break node;
                }
                self.front_stack.pop();
            };
            match next_node.as_ref() {
                Node::Leaf { items, .. } => self.front_leaf = items.iter(),
                Node::Branch { children, .. } => self.front_stack.push(children.iter()),
            }
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}

impl DoubleEndedIterator for Iter<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        if self.remaining == 0 {
            return None;
        }
        loop {
            if let Some(it) = self.back_leaf.next_back() {
                self.remaining -= 1;
                return Some(it);
            }
            let next_node = loop {
                let top = self.back_stack.last_mut()?;
                if let Some(node) = top.next_back() {
                    break node;
                }
                self.back_stack.pop();
            };
            match next_node.as_ref() {
                Node::Leaf { items, .. } => self.back_leaf = items.iter(),
                Node::Branch { children, .. } => self.back_stack.push(children.iter()),
            }
        }
    }
}

impl ExactSizeIterator for Iter<'_> {
    fn len(&self) -> usize {
        self.remaining
    }
}

pub struct IterMut<'a> {
    stack: Vec<std::slice::IterMut<'a, Arc<Node>>>,
    leaf: std::slice::IterMut<'a, Arc<Item>>,
    remaining: usize,
}

impl<'a> Iterator for IterMut<'a> {
    type Item = &'a mut Arc<Item>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining == 0 {
            return None;
        }
        loop {
            if let Some(it) = self.leaf.next() {
                self.remaining -= 1;
                return Some(it);
            }
            let next_node = loop {
                let top = self.stack.last_mut()?;
                if let Some(node) = top.next() {
                    break node;
                }
                self.stack.pop();
            };
            match Arc::make_mut(next_node) {
                Node::Leaf { items, flags } => {
                    flags.store(DIRTY, Ordering::Relaxed);
                    self.leaf = items.iter_mut();
                }
                Node::Branch { children, flags, .. } => {
                    flags.store(DIRTY, Ordering::Relaxed);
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

impl<'a> IntoIterator for &'a ItemList {
    type Item = &'a Arc<Item>;
    type IntoIter = Iter<'a>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a> IntoIterator for &'a mut ItemList {
    type Item = &'a mut Arc<Item>;
    type IntoIter = IterMut<'a>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

impl IntoIterator for ItemList {
    type Item = Arc<Item>;
    type IntoIter = std::vec::IntoIter<Arc<Item>>;

    fn into_iter(self) -> Self::IntoIter {
        let v: Vec<Arc<Item>> = self.iter().cloned().collect();
        v.into_iter()
    }
}

impl Serialize for ItemList {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.iter())
    }
}

impl<'de> Deserialize<'de> for ItemList {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ItemListVisitor;
        impl<'de> Visitor<'de> for ItemListVisitor {
            type Value = ItemList;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a sequence of spread items")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut items = Vec::with_capacity(seq.size_hint().unwrap_or(0).min(1024));
                while let Some(it) = seq.next_element::<Arc<Item>>()? {
                    items.push(it);
                }
                Ok(ItemList::from_vec(items))
            }
        }
        deserializer.deserialize_seq(ItemListVisitor)
    }
}

#[cfg(test)]
mod tests {
    use designcraft_geom::{Rect, shapes};

    use super::*;
    use crate::flex::FlexLayout;
    use crate::ids::{AssetId, ItemId, LayerId, StoryId};
    use crate::item::{Content, ContourType, Graphic, LiveCaption, Shape, TextFrame, TextFrameOptions, WrapMode};

    fn dummy(id: u64) -> Arc<Item> {
        Arc::new(Item::new(ItemId(id), LayerId(1), Shape::Rectangle, shapes::rectangle(Rect::new(0.0, 0.0, 10.0, 10.0))))
    }

    #[test]
    fn matches_vec_across_pushes_inserts_removes_and_cow_clones() {
        let mut list = ItemList::new();
        let mut model: Vec<Arc<Item>> = Vec::new();
        let mut snapshots: Vec<(ItemList, Vec<Arc<Item>>)> = Vec::new();

        // Push across 3 tree levels (> 64*64 = 4,096 items).
        for i in 0..4200u64 {
            let it = dummy(i);
            list.push(Arc::clone(&it));
            model.push(it);
            if i == 63 || i == 64 || i == 128 || i == 4095 || i == 4096 {
                snapshots.push((list.clone(), model.clone()));
            }
        }
        assert_eq!(list.len(), model.len());
        assert_eq!(list.iter().map(|i| i.id).collect::<Vec<_>>(), model.iter().map(|i| i.id).collect::<Vec<_>>());
        assert_eq!(list.iter().rev().map(|i| i.id).collect::<Vec<_>>(), model.iter().rev().map(|i| i.id).collect::<Vec<_>>());

        // Interleaved double-ended iteration never duplicates or skips.
        let mut it = list.iter();
        let mut m = model.iter();
        for step in 0..list.len() {
            if step % 2 == 0 {
                assert_eq!(it.next().map(|x| x.id), m.next().map(|x| x.id));
            } else {
                assert_eq!(it.next_back().map(|x| x.id), m.next_back().map(|x| x.id));
            }
        }
        assert!(it.next().is_none());
        assert!(it.next_back().is_none());

        // Middle inserts and removes across chunk boundaries.
        for (pos, id) in [(0, 90001), (32, 90002), (64, 90003), (2000, 90004), (4200, 90005)] {
            let it = dummy(id);
            list.insert(pos, Arc::clone(&it));
            model.insert(pos, it);
        }
        for pos in [0, 63, 64, 1500] {
            assert_eq!(list.remove(pos).id, model.remove(pos).id);
        }
        let last = model.len() - 1;
        assert_eq!(list.remove(last).id, model.remove(last).id);
        list.swap(5, 3000);
        model.swap(5, 3000);
        assert_eq!(list.iter().map(|i| i.id).collect::<Vec<_>>(), model.iter().map(|i| i.id).collect::<Vec<_>>());

        // Earlier CoW snapshots stayed untouched.
        for (snap, expected) in snapshots {
            assert_eq!(snap.len(), expected.len());
            assert_eq!(snap.iter().map(|i| i.id).collect::<Vec<_>>(), expected.iter().map(|i| i.id).collect::<Vec<_>>());
        }

        // Retain and truncate preserve order and shrink cleanly.
        list.retain(|it| it.id.0 % 7 == 0);
        model.retain(|it| it.id.0 % 7 == 0);
        assert_eq!(list.iter().map(|i| i.id).collect::<Vec<_>>(), model.iter().map(|i| i.id).collect::<Vec<_>>());
        list.truncate(70);
        model.truncate(70);
        assert_eq!(list.iter().map(|i| i.id).collect::<Vec<_>>(), model.iter().map(|i| i.id).collect::<Vec<_>>());
    }

    #[test]
    fn flags_track_mutations_and_nested_groups() {
        let mut list = ItemList::new();
        for i in 0..200u64 {
            list.push(dummy(i));
        }
        assert_eq!(list.flags(), 0);

        // Mutating through `get_mut` invalidates cached flags.
        Arc::make_mut(list.get_mut(130).unwrap()).flex = Some(FlexLayout::default());
        assert!(list.has_any(ItemFlags::FLEX));
        assert!(!list.has_any(ItemFlags::AUTO_SIZE | ItemFlags::LIVE_CAPTION | ItemFlags::ALPHA_WRAP));

        // Nested items inside a group contribute to flags.
        let mut auto = Item::new(ItemId(500), LayerId(1), Shape::Rectangle, shapes::rectangle(Rect::new(0.0, 0.0, 10.0, 10.0)));
        auto.content =
            Content::Text(TextFrame { story: StoryId(1), options: TextFrameOptions { auto_size: AutoSize::HeightOnly, ..Default::default() } });
        let mut alpha = Item::new(ItemId(501), LayerId(1), Shape::Rectangle, shapes::rectangle(Rect::new(0.0, 0.0, 10.0, 10.0)));
        alpha.content = Content::Graphic(Graphic {
            transparency: Default::default(),
            source_asset: None,
            layer_options: None,
            asset: AssetId(1),
            size: (10.0, 10.0),
            xf: designcraft_geom::Affine::IDENTITY,
            clip: None,
            auto_fit: Default::default(),
            fit_align: 4,
            crop: [0.0; 4],
            wrap: Default::default(),
            fill: Default::default(),
            color: None,
        });
        alpha.wrap.mode = WrapMode::Contour;
        alpha.wrap.contour = ContourType::AlphaChannel;
        let mut caption = Item::new(ItemId(502), LayerId(1), Shape::Rectangle, shapes::rectangle(Rect::new(0.0, 0.0, 10.0, 10.0)));
        caption.live_caption = Some(LiveCaption { source: ItemId(501), template: "<Name>".into() });
        let mut group = Item::new(ItemId(503), LayerId(1), Shape::Group, shapes::rectangle(Rect::new(0.0, 0.0, 10.0, 10.0)));
        group.content = Content::Group { items: vec![Arc::new(auto), Arc::new(alpha), Arc::new(caption)] };
        list.push(Arc::new(group));

        assert_eq!(list.flags(), ItemFlags::ALL);
        let mut auto_ids = Vec::new();
        list.for_each_with_flag(ItemFlags::AUTO_SIZE, |it| auto_ids.push(it.id));
        assert_eq!(auto_ids, vec![ItemId(503)]);

        // Removing the group clears those flags.
        list.pop();
        assert_eq!(list.flags(), ItemFlags::FLEX);
    }

    #[test]
    fn json_roundtrip_matches_vec_wire_format() {
        let items: Vec<Arc<Item>> = (0..80u64).map(dummy).collect();
        let list = ItemList::from_vec(items.clone());
        let list_json = serde_json::to_string(&list).unwrap();
        let vec_json = serde_json::to_string(&items).unwrap();
        assert_eq!(list_json, vec_json);
        let back: ItemList = serde_json::from_str(&list_json).unwrap();
        assert_eq!(back, list);
    }

    #[test]
    fn debug_output_ignores_internal_cache_state() {
        let items: Vec<Arc<Item>> = (0..80u64).map(dummy).collect();
        let populated = ItemList::from_vec(items.clone());
        let _ = populated.flags();
        let dirty = ItemList::from_vec(items);
        assert_eq!(populated, dirty);
        assert_eq!(format!("{populated:?}"), format!("{dirty:?}"));
    }
}
