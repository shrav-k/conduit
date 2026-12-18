//! SCH-009 has two different walks. Conflicts follow allOf and references
//! even without an instance. Filling follows references and present values.
use super::*;
use std::rc::Rc;

type Id = *const Value;
type Group<'a> = Vec<SchemaPosition<'a>>;

impl<'a> SchemaPosition<'a> {
    fn id(self) -> Id {
        std::ptr::from_ref(self.schema)
    }

    fn unconditional(self, env: &'a Environment, core: &str) -> Result<Group<'a>> {
        let mut edges = vec![];
        if let Some(r) = self.schema["$ref"].as_str() {
            edges.push(env.target(self, r, core)?);
        }
        if let Some(all) = self.schema["allOf"].as_array() {
            edges.extend(all.iter().rev().map(|sub| self.at(sub)));
        }
        Ok(edges)
    }
}

// A property and several patterns can point to the same child. Its keys
// are stable across insertions, unlike addresses inside the mutable map.
// Reuse only a fill which left this subtree unchanged. Another branch may
// expose a new object in which defaults can now apply.
#[derive(Default)]
struct Filled {
    finished: BTreeSet<Id>,
    children: BTreeMap<String, Filled>,
}
impl Filled {
    fn child(&mut self, key: &str) -> &mut Self {
        self.children.entry(key.to_owned()).or_default()
    }
}

impl Environment {
    pub(super) fn target<'a>(
        &'a self,
        pos: SchemaPosition<'a>,
        r: &str,
        core: &str,
    ) -> Result<SchemaPosition<'a>> {
        if r == "#" || r.starts_with("#/") {
            let sub = pos
                .root
                .pointer(&unfragment(&r[1..])?)
                .ok_or("SCH-015: dangling pointer")?;
            return Ok(pos.at(sub));
        }
        let c = self.resolve(pos.scope, r, core)?;
        let scope = self.scopes.get_key_value(&c.0).ok_or("missing scope")?.0;
        let schema = self.schema(&c)?;
        Ok(SchemaPosition {
            scope,
            root: schema,
            schema,
        })
    }

    pub(super) fn filled(
        &self,
        scope: &str,
        root: &Value,
        schema: &Value,
        value: &Value,
        core: &str,
        depth: usize,
    ) -> Result<Value> {
        let mut output = value.clone();
        self.fill_present(
            SchemaPosition {
                scope,
                root,
                schema,
            },
            &mut output,
            core,
            depth,
            &formats::Patterns::default(),
            &mut Filled::default(),
        )?;
        Ok(output)
    }

    fn fill_present<'a>(
        &'a self,
        mut pos: SchemaPosition<'a>,
        value: &mut Value,
        core: &str,
        depth: usize,
        compiled: &formats::Patterns,
        state: &mut Filled,
    ) -> Result<bool> {
        if depth > conduit_loader::MAX_DEPTH {
            return Err("SUB-011: default expansion exceeds DL10 nesting limit".into());
        }
        if !(value.is_array() || value.is_object()) {
            return Ok(false);
        }
        let mut changed = false;
        let mut seen = BTreeSet::new();
        while !state.finished.contains(&pos.id()) && seen.insert(pos.id()) {
            let part = pos.schema;
            if let Some(object) = value.as_object_mut() {
                let properties = part.get("properties").and_then(Value::as_object);
                if let Some(properties) = properties {
                    for (name, sub) in properties {
                        if !object.contains_key(name)
                            && let Some(default) = sub.get("default")
                        {
                            changed = true;
                            object.insert(name.clone(), default.clone());
                        }
                    }
                }
                let patterns = part["patternProperties"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .map(|(pattern, sub)| {
                        Ok((
                            compiled
                                .get(pattern)
                                .map_err(|e| format!("{}: {e}", e.rule()))?,
                            sub,
                        ))
                    })
                    .collect::<Result<Vec<_>>>()?;
                if properties.is_some()
                    || !patterns.is_empty()
                    || part.get("additionalProperties").is_some()
                {
                    for (name, held) in object.iter_mut() {
                        if !held.is_object()
                            && !held.is_array()
                            && depth < conduit_loader::MAX_DEPTH
                        {
                            continue;
                        }
                        let property = properties.and_then(|p| p.get(name));
                        let mut matched = property.is_some();
                        if let Some(sub) = property {
                            changed |= self.fill_present(
                                pos.at(sub),
                                held,
                                core,
                                depth + 1,
                                compiled,
                                state.child(name),
                            )?;
                        }
                        for (re, sub) in &patterns {
                            if re.is_match(name) {
                                matched = true;
                                changed |= self.fill_present(
                                    pos.at(sub),
                                    held,
                                    core,
                                    depth + 1,
                                    compiled,
                                    state.child(name),
                                )?;
                            }
                        }
                        if !matched && let Some(sub) = part.get("additionalProperties") {
                            changed |= self.fill_present(
                                pos.at(sub),
                                held,
                                core,
                                depth + 1,
                                compiled,
                                state.child(name),
                            )?;
                        }
                    }
                }
            } else if let Some(items) = value.as_array_mut() {
                let prefix = part["prefixItems"].as_array();
                for (index, item) in items.iter_mut().enumerate() {
                    if let Some(sub) = prefix
                        .and_then(|a| a.get(index))
                        .or_else(|| part.get("items"))
                        && (item.is_object()
                            || item.is_array()
                            || depth >= conduit_loader::MAX_DEPTH)
                    {
                        changed |= self.fill_present(
                            pos.at(sub),
                            item,
                            core,
                            depth + 1,
                            compiled,
                            state.child(&index.to_string()),
                        )?;
                    }
                }
            }
            let Some(r) = part["$ref"].as_str() else {
                break;
            };
            pos = self.target(pos, r, core)?;
        }
        if changed {
            state.finished.clear();
        } else {
            state.finished.extend(seen);
        }
        Ok(changed)
    }
}

const LIMIT: usize = 64;

fn children<'a>(pos: SchemaPosition<'a>, mut add: impl FnMut(String, SchemaPosition<'a>)) {
    for k in ["properties", "patternProperties"] {
        for (name, sub) in pos.schema[k].as_object().into_iter().flatten() {
            add(format!("/{k}/{}", token(name)), pos.at(sub));
        }
    }
    for k in ["items", "additionalProperties"] {
        if let Some(sub) = pos.schema.get(k) {
            add(format!("/{k}"), pos.at(sub));
        }
    }
    if let Some(prefix) = pos.schema["prefixItems"].as_array() {
        for (index, sub) in prefix.iter().enumerate() {
            add(format!("/prefixItems/{index}"), pos.at(sub));
        }
    }
}

// One value suffices to detect a conflict, including when an entire
// chain supplies the same default. Only displayed faults need all values.
#[derive(Clone, Copy, Default)]
struct Summary<'a> {
    value: Option<&'a Value>,
    conflict: bool,
}
impl<'a> Summary<'a> {
    fn merge(&mut self, other: Self) {
        self.conflict |= other.conflict;
        if let Some(value) = other.value
            && !self.conflict
        {
            self.conflict = !equal(self.value.get_or_insert(value), value);
        }
    }
}
fn equal(a: &Value, b: &Value) -> bool {
    a == b || {
        crate::work::compile();
        conduit_loader::compile(&json!({"const":a})).is_ok_and(|v| v.is_valid(b))
    }
}
// Equal defaults count once. Of equal numbers written differently, such as
// 1 and 1.0, show the spelling that sorts first, whatever the traversal.
fn unique_defaults<'a>(parts: &Group<'a>) -> Vec<&'a Value> {
    let mut values: Vec<&Value> = vec![];
    for value in parts.iter().filter_map(|p| p.schema.get("default")) {
        match values.iter_mut().find(|other| equal(other, value)) {
            Some(other) if value.to_string().cmp(&other.to_string()).is_lt() => *other = value,
            Some(_) => {}
            None => values.push(value),
        }
    }
    values
}

type Labels = Rc<BTreeSet<usize>>;

// Share a set when one side already holds the other, so that a chain of
// links with the same property names keeps one set, not one per link.
fn joined(a: &Labels, b: &Labels) -> Labels {
    if b.is_subset(a) {
        a.clone()
    } else if a.is_subset(b) {
        b.clone()
    } else {
        Rc::new(a.union(b).copied().collect())
    }
}

// A position with what its $ref and allOf apply at the same instance
// location: their summary, and the keyword paths of all their children.
struct Node<'a> {
    pos: SchemaPosition<'a>,
    index: u64,
    next: Group<'a>,
    own: BTreeMap<usize, SchemaPosition<'a>>,
    summary: Summary<'a>,
    labels: Labels,
}

// The positions applying at one instance location form a place, a set
// kept in a hash-consed Patricia trie over position indexes (Okasaki and
// Gill). An equal set is the same place, as many use sites and paths share
// it, and a union keeps the parts it does not change: a chain whose links
// each add a position adds a constant number of trie nodes per link. Trie
// operations recurse only along the bits of an index.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Shape {
    Leaf(u64),
    // The common prefix above the branching bit, the bit, and the subsets
    // with that bit clear and set.
    Branch(u64, u64, usize, usize),
}

fn above(key: u64, bit: u64) -> u64 {
    key & !((bit << 1) - 1)
}

struct Place<'a> {
    shape: Shape,
    summary: Summary<'a>,
    labels: Labels,
    edges: Vec<(usize, usize)>,
    productive: bool,
}

#[derive(Clone, Copy)]
enum Task {
    Node(Id),
    Place(usize),
}

#[derive(Default)]
pub(super) struct Conflicts<'a> {
    nodes: BTreeMap<Id, Node<'a>>,
    order: Vec<Id>,
    shapes: BTreeMap<Shape, usize>,
    unions: BTreeMap<(usize, usize), usize>,
    places: Vec<Place<'a>>,
    names: Vec<String>,
    labels: BTreeMap<String, usize>,
    from_node: BTreeMap<(Id, usize), Option<usize>>,
    from_place: BTreeMap<(usize, usize), Option<usize>>,
    starts: Vec<(String, SchemaPosition<'a>, bool)>,
    children: BTreeSet<Id>,
}

impl<'a> Conflicts<'a> {
    pub(super) fn start(&mut self, pos: SchemaPosition<'a>, at: String) {
        let top = !self.children.contains(&pos.id());
        children(pos, |_, child| {
            self.children.insert(child.id());
        });
        self.starts.push((at, pos, top));
    }

    fn label(&mut self, name: String) -> usize {
        let next = self.names.len();
        *self.labels.entry(name).or_insert_with_key(|name| {
            self.names.push(name.clone());
            next
        })
    }

    // Cycles at a single location were checked before admission. Summarize
    // each position once, bottom up, without a recursion per reference.
    fn close(&mut self, env: &'a Environment, start: SchemaPosition<'a>, core: &str) -> Result<()> {
        let mut pending = vec![(start, false)];
        let mut active = BTreeSet::new();
        while let Some((pos, leaving)) = pending.pop() {
            crate::work::step();
            if self.nodes.contains_key(&pos.id()) {
                continue;
            }
            let next = pos.unconditional(env, core)?;
            if !leaving {
                if !active.insert(pos.id()) {
                    return Err(format!("SUB-005: {}", conduit_loader::CYCLE_REPAIR));
                }
                pending.push((pos, true));
                pending.extend(next.into_iter().map(|p| (p, false)));
                continue;
            }
            active.remove(&pos.id());
            let mut named = vec![];
            children(pos, |path, child| named.push((path, child)));
            let own: BTreeMap<_, _> = named
                .into_iter()
                .map(|(path, child)| (self.label(path), child))
                .collect();
            let mut summary = Summary {
                value: pos.schema.get("default"),
                conflict: false,
            };
            let mut labels: Labels = Rc::new(own.keys().copied().collect());
            for edge in next.iter().rev() {
                let suffix = &self.nodes[&edge.id()];
                summary.merge(suffix.summary);
                labels = joined(&labels, &suffix.labels);
            }
            // A pure local alias contributes no defaults, paths or withholding rules.
            // Keep its own diagnostic start, but share the target's entire place.
            let index = if pos.schema.as_object().is_some_and(|m| {
                m.len() == 1
                    && m.get("$ref")
                        .and_then(Value::as_str)
                        .is_some_and(|r| r == "#" || r.starts_with("#/"))
            }) {
                self.nodes[&next[0].id()].index
            } else {
                self.order.push(pos.id());
                self.order.len() as u64 - 1
            };
            self.nodes.insert(
                pos.id(),
                Node {
                    pos,
                    index,
                    next,
                    own,
                    summary,
                    labels,
                },
            );
        }
        Ok(())
    }

    fn intern(&mut self, shape: Shape, summary: Summary<'a>, labels: Labels) -> usize {
        crate::work::step();
        *self.shapes.entry(shape).or_insert_with(|| {
            self.places.push(Place {
                shape,
                summary,
                labels,
                edges: vec![],
                productive: false,
            });
            self.places.len() - 1
        })
    }

    // The place of one position alone.
    fn closure(&mut self, id: Id) -> usize {
        let node = &self.nodes[&id];
        let (index, summary, labels) = (node.index, node.summary, node.labels.clone());
        self.intern(Shape::Leaf(index), summary, labels)
    }

    fn branch(&mut self, prefix: u64, bit: u64, clear: usize, set: usize) -> usize {
        let mut summary = self.places[clear].summary;
        summary.merge(self.places[set].summary);
        let labels = joined(&self.places[clear].labels, &self.places[set].labels);
        self.intern(Shape::Branch(prefix, bit, clear, set), summary, labels)
    }

    // Two disjoint sets whose keys differ above both their branching bits.
    fn join(&mut self, p: u64, s: usize, q: u64, t: usize) -> usize {
        let bit = 1 << (63 - (p ^ q).leading_zeros());
        if p & bit == 0 {
            self.branch(above(p, bit), bit, s, t)
        } else {
            self.branch(above(p, bit), bit, t, s)
        }
    }

    fn key(&self, t: usize) -> (u64, u64) {
        match self.places[t].shape {
            Shape::Leaf(k) => (k, 0),
            Shape::Branch(p, m, _, _) => (p, m),
        }
    }

    fn merge(&mut self, s: usize, t: usize) -> usize {
        crate::work::step();
        if s == t {
            return s;
        }
        let pair = (s.min(t), s.max(t));
        if let Some(&u) = self.unions.get(&pair) {
            return u;
        }
        let ((p, m), (q, n)) = (self.key(s), self.key(t));
        let shapes = (self.places[s].shape, self.places[t].shape);
        let result = if m == n && p == q {
            // Two branches with the same prefix and bit; equal leaves are one place.
            let (Shape::Branch(_, _, s0, s1), Shape::Branch(_, _, t0, t1)) = shapes else {
                unreachable!("an interned leaf is one place")
            };
            let (clear, set) = (self.merge(s0, t0), self.merge(s1, t1));
            self.branch(p, m, clear, set)
        } else if m > n && above(q, m) == p {
            // t lies within one side of s.
            let Shape::Branch(_, _, s0, s1) = shapes.0 else {
                unreachable!("a leaf has no bit")
            };
            if q & m == 0 {
                let clear = self.merge(s0, t);
                self.branch(p, m, clear, s1)
            } else {
                let set = self.merge(s1, t);
                self.branch(p, m, s0, set)
            }
        } else if n > m && above(p, n) == q {
            let Shape::Branch(_, _, t0, t1) = shapes.1 else {
                unreachable!("a leaf has no bit")
            };
            if p & n == 0 {
                let clear = self.merge(s, t0);
                self.branch(q, n, clear, t1)
            } else {
                let set = self.merge(s, t1);
                self.branch(q, n, t0, set)
            }
        } else {
            self.join(p, s, q, t)
        };
        self.unions.insert(pair, result);
        result
    }

    fn union(&mut self, a: Option<usize>, b: Option<usize>) -> Option<usize> {
        match (a, b) {
            (Some(a), Some(b)) => Some(self.merge(a, b)),
            _ => a.or(b),
        }
    }

    fn known(&self, task: Task, label: usize) -> Option<Option<usize>> {
        match task {
            Task::Node(id) => self.from_node.get(&(id, label)).copied(),
            Task::Place(i) => self.from_place.get(&(i, label)).copied(),
        }
    }

    // The place reached from `place` through the children at `label`: the
    // union over the place's positions. Each position and each trie node
    // answers once per label, bottom up, without a recursion per reference.
    fn child(
        &mut self,
        env: &'a Environment,
        core: &str,
        label: usize,
        place: usize,
    ) -> Result<Option<usize>> {
        let mut pending = vec![(Task::Place(place), false)];
        while let Some((task, ready)) = pending.pop() {
            crate::work::step();
            if self.known(task, label).is_some() {
                continue;
            }
            let parts: Vec<Task> = match task {
                Task::Node(id) => self.nodes[&id]
                    .next
                    .iter()
                    .map(|p| p.id())
                    .filter(|id| self.nodes[id].labels.contains(&label))
                    .map(Task::Node)
                    .collect(),
                Task::Place(i) => match self.places[i].shape {
                    Shape::Leaf(k) => vec![Task::Node(self.order[k as usize])],
                    Shape::Branch(_, _, a, b) => [a, b]
                        .into_iter()
                        .filter(|&p| self.places[p].labels.contains(&label))
                        .map(Task::Place)
                        .collect(),
                },
            };
            if !ready {
                pending.push((task, true));
                pending.extend(parts.into_iter().map(|part| (part, false)));
                continue;
            }
            let mut found = None;
            if let Task::Node(id) = task
                && let Some(&child) = self.nodes[&id].own.get(&label)
            {
                self.close(env, child, core)?;
                found = Some(self.closure(child.id()));
            }
            for part in parts {
                let reached = self.known(part, label).expect("parts answer first");
                found = self.union(found, reached);
            }
            match task {
                Task::Node(id) => self.from_node.insert((id, label), found),
                Task::Place(i) => self.from_place.insert((i, label), found),
            };
        }
        Ok(self.from_place[&(place, label)])
    }

    fn build(&mut self, env: &'a Environment, core: &str, starts: &[usize]) -> Result<()> {
        let mut parents: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        let mut productive = vec![];
        let mut built = BTreeSet::new();
        let mut pending = starts.to_vec();
        while let Some(i) = pending.pop() {
            crate::work::step();
            if !built.insert(i) {
                continue;
            }
            if self.places[i].summary.conflict {
                productive.push(i);
            }
            let labels = self.places[i].labels.clone();
            let mut edges = vec![];
            for &label in labels.iter() {
                if let Some(child) = self.child(env, core, label, i)? {
                    edges.push((label, child));
                    parents.entry(child).or_default().push(i);
                    pending.push(child);
                }
            }
            edges.sort_by(|a, b| self.names[a.0].cmp(&self.names[b.0]));
            self.places[i].edges = edges;
        }
        // A recursive component with no conflict needs no path enumeration.
        while let Some(i) = productive.pop() {
            crate::work::step();
            if !self.places[i].productive {
                self.places[i].productive = true;
                productive.extend(parents.remove(&i).unwrap_or_default());
            }
        }
        Ok(())
    }

    fn describe(&self, env: &Environment, i: usize, at: &str, core: &str) -> Result<Value> {
        // The full closure (including aliases that only govern withholding)
        // is needed only for a conflict that will actually be displayed.
        let mut subsets = vec![i];
        let mut leaves = vec![];
        while let Some(p) = subsets.pop() {
            crate::work::step();
            match self.places[p].shape {
                Shape::Leaf(k) => leaves.push(self.order[k as usize]),
                Shape::Branch(_, _, clear, set) => subsets.extend([set, clear]),
            }
        }
        let mut pending: Vec<Id> = leaves.into_iter().rev().collect();
        let mut seen = BTreeSet::new();
        let mut parts = vec![];
        while let Some(id) = pending.pop() {
            crate::work::step();
            if seen.insert(id) {
                let node = &self.nodes[&id];
                parts.push(node.pos);
                pending.extend(node.next.iter().map(|p| p.id()));
            }
        }
        let mut values = vec![];
        for value in unique_defaults(&parts) {
            let mut display = value.clone();
            for p in &parts {
                env.withhold_values(p.scope, p.root, p.schema, &mut display, core);
            }
            values.push(display.to_string());
        }
        values.sort();
        Ok(diagnostic(
            "SCH-009",
            at,
            &format!(
                "conflicting unconditional defaults at {at}: {}",
                values.join(" and ")
            ),
        ))
    }

    pub(super) fn report(
        mut self,
        env: &'a Environment,
        core: &str,
        report: &mut Report,
        results: &mut Vec<Value>,
    ) -> Result<()> {
        let mut starts = vec![];
        for (at, pos, top) in std::mem::take(&mut self.starts) {
            self.close(env, pos, core)?;
            starts.push((at, self.closure(pos.id()), top));
        }
        let places: Vec<usize> = starts.iter().map(|&(_, i, _)| i).collect();
        self.build(env, core, &places)?;
        let mut counts = vec![None; self.places.len()];
        let mut active = BTreeSet::new();
        let mut path = String::new();
        // Count suffixes once. Only unfold shared suffixes for the displayed
        // paths. A recursive return to the same place adds no new conflict.
        for (at, index, top) in &starts {
            path.clone_from(at);
            let mut stack = vec![(*index, at.len(), "", None)];
            let mut count = 0usize;
            while let Some((i, len, suffix, leave)) = stack.pop() {
                crate::work::step();
                if let Some(start) = leave {
                    counts[i] = Some(count - start);
                    active.remove(&i);
                    path.truncate(len);
                    continue;
                }
                let place = &self.places[i];
                if !place.productive || active.contains(&i) {
                    continue;
                }
                if report.shown == LIMIT
                    && let Some(n) = counts[i]
                {
                    count = count.saturating_add(n);
                    continue;
                }
                active.insert(i);
                path.truncate(len);
                path.push_str(suffix);
                stack.push((i, len, "", Some(count)));
                if place.summary.conflict {
                    count = count.saturating_add(1);
                    if report.shown < LIMIT {
                        let diagnostic = self.describe(env, i, &path, core)?;
                        if !results.contains(&diagnostic) {
                            report.shown += 1;
                            report.last = results.len();
                            results.push(diagnostic);
                        }
                    }
                }
                for &(label, child) in place.edges.iter().rev() {
                    stack.push((child, path.len(), self.names[label].as_str(), None));
                }
            }
            if *top {
                report.total = report.total.saturating_add(count);
            }
        }
        Ok(())
    }
}
#[derive(Default)]
pub(super) struct Report {
    total: usize,
    shown: usize,
    last: usize,
}
impl Report {
    pub(super) fn finish(self, results: &mut [Value]) {
        if self.total > LIMIT && self.shown == LIMIT {
            let text = &mut results[self.last]["message"]["text"];
            let total = self.total;
            let qualifier = if total == usize::MAX { "at least " } else { "" };
            *text = json!(format!(
                "{}. Showing the first {LIMIT} of {qualifier}{total} conflicting paths. Resolve the differing defaults.",
                text.as_str().unwrap()
            ));
        }
    }
}
