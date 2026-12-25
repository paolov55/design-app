//! Layer groups.
//!
//! The layers stay one flat stack. A layer names the group it is in, a group
//! may sit inside another, and the members of a group are always next to each
//! other in the stack. Grouping is shared by every format; hiding or locking a
//! group acts on its layers, so the editing scope applies as usual.

use crate::model::numbered;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;
use tandem_i18n::{noop, tr};

use serde::{Deserialize, Serialize};

use crate::model::{Document, Layer, LayerId};

pub type GroupId = u64;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub id: GroupId,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<GroupId>,
    /// The numbers of a chart, if the group is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chart: Option<Box<crate::chart::ChartData>>,
    /// The settings of a table, if the group is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<Box<crate::table::TableData>>,
    /// How the members stack themselves, if the group has auto layout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto: Option<Box<crate::autolayout::AutoLayout>>,
}

/// Something that moves as one among its neighbours: a layer or a whole group.
enum Node {
    Layer(Box<Layer>),
    Group(GroupId, Vec<Node>),
}

impl Node {
    fn flatten(self, out: &mut Vec<Layer>) {
        match self {
            Node::Layer(layer) => out.push(*layer),
            Node::Group(_, children) => children.into_iter().for_each(|c| c.flatten(out)),
        }
    }
}

/// The length of the start that two paths share.
fn common(a: &[GroupId], b: &[GroupId]) -> usize {
    a.iter().zip(b).take_while(|(x, y)| x == y).count()
}

impl Document {
    pub fn group(&self, id: GroupId) -> Option<&Group> {
        self.groups.iter().find(|g| g.id == id)
    }

    /// A group and the groups around it, outermost first.
    pub fn group_chain(&self, group: Option<GroupId>) -> Vec<GroupId> {
        let mut chain = Vec::new();
        let mut next = group;
        while let Some(id) = next {
            let Some(group) = self.group(id) else { break };
            // A damaged file could make a group its own ancestor.
            if chain.contains(&id) {
                break;
            }
            chain.push(id);
            next = group.parent;
        }
        chain.reverse();
        chain
    }

    /// The groups a layer is in, outermost first.
    pub fn group_path(&self, layer: LayerId) -> Vec<GroupId> {
        self.group_chain(self.layer(layer).and_then(|l| l.group))
    }

    /// The layers of a group and of the groups inside it, bottom to top.
    pub fn group_members(&self, group: GroupId) -> Vec<LayerId> {
        self.layers
            .iter()
            .filter(|l| self.group_chain(l.group).contains(&group))
            .map(|l| l.id)
            .collect()
    }

    /// The groups whose every layer is in `ids`, leaving out groups inside
    /// another such group.
    pub fn whole_groups(&self, ids: &[LayerId]) -> Vec<GroupId> {
        let ids: BTreeSet<LayerId> = ids.iter().copied().collect();
        let mut found = Vec::new();
        for id in &ids {
            let whole = self.group_path(*id).into_iter().find(|g| {
                self.group_members(*g)
                    .iter()
                    .all(|member| ids.contains(member))
            });
            if let Some(group) = whole
                && !found.contains(&group)
            {
                found.push(group);
            }
        }
        found
    }

    /// `ids` split into the things that move as one when they are arranged:
    /// each group whose every layer is named, and every other layer on its own.
    /// With all of `ids` inside the group `within`, only the groups under it
    /// count.
    pub fn units(&self, ids: &[LayerId], within: Option<GroupId>) -> Vec<Vec<LayerId>> {
        let inside = self.group_chain(within);
        let named: BTreeSet<LayerId> = ids.iter().copied().collect();
        let depth = if ids
            .iter()
            .all(|id| self.group_path(*id).starts_with(&inside))
        {
            inside.len()
        } else {
            0
        };
        let mut taken = BTreeSet::new();
        let mut units = Vec::new();
        for id in ids {
            if taken.contains(id) {
                continue;
            }
            let unit = self
                .group_path(*id)
                .into_iter()
                .skip(depth)
                .map(|group| self.group_members(group))
                .find(|members| members.iter().all(|m| named.contains(m)))
                .unwrap_or_else(|| vec![*id]);
            taken.extend(unit.iter().copied());
            units.push(unit);
        }
        units
    }

    /// Puts the given layers, and any group they cover completely, into a new
    /// group where the topmost of them is.
    pub fn group_layers(&mut self, ids: &[LayerId]) -> Result<GroupId, String> {
        let ids: Vec<LayerId> = self
            .layers
            .iter()
            .filter(|l| ids.contains(&l.id))
            .map(|l| l.id)
            .collect();
        let Some(&top) = ids.last() else {
            return Err(tr("Select the layers to group first.").into());
        };
        let whole = self.whole_groups(&ids);
        // What each picked unit is in now; the new group goes where all are.
        let paths: Vec<Vec<GroupId>> = ids
            .iter()
            .map(|id| {
                let mut path = self.group_path(*id);
                if let Some(at) = path.iter().position(|g| whole.contains(g)) {
                    path.truncate(at);
                }
                path
            })
            .collect();
        let shared = paths
            .iter()
            .skip(1)
            .fold(paths[0].len(), |n, p| n.min(common(&paths[0], p)));
        let parent = paths[0][..shared].last().copied();

        let id = self.take_id();
        let name = numbered(noop("Group {number}"), self.groups.len() + 1);
        for group in &mut self.groups {
            if whole.contains(&group.id) {
                group.parent = Some(id);
            }
        }
        self.groups.push(Group {
            id,
            name,
            parent,
            chart: None,
            table: None,
            auto: None,
        });
        let loose: Vec<LayerId> = ids
            .iter()
            .copied()
            .filter(|l| !self.group_path(*l).contains(&id))
            .collect();
        for layer in &mut self.layers {
            if loose.contains(&layer.id) {
                layer.group = Some(id);
            }
        }

        // Gather them where the topmost one is.
        let below = self
            .layers
            .iter()
            .take_while(|l| l.id != top)
            .filter(|l| !ids.contains(&l.id))
            .count();
        let (picked, mut rest): (Vec<Layer>, Vec<Layer>) = std::mem::take(&mut self.layers)
            .into_iter()
            .partition(|l| ids.contains(&l.id));
        rest.splice(below..below, picked);
        self.layers = rest;
        self.tidy_groups();
        Ok(id)
    }

    /// Makes groups of layers that are already next to each other, such as
    /// those read from another program's file: each a name and positions in the
    /// stack, inner groups before the ones around them. A command for each
    /// would take minutes on a file with thousands.
    pub fn group_runs(&mut self, runs: Vec<(String, Range<usize>)>) {
        // Where each new group is in the list, to find what is around it.
        let mut made: HashMap<GroupId, usize> = HashMap::new();
        for (name, run) in runs {
            if run.end > self.layers.len() || run.is_empty() {
                continue;
            }
            let id = self.take_id();
            made.insert(id, self.groups.len());
            self.groups.push(Group {
                id,
                name,
                parent: None,
                chart: None,
                table: None,
                auto: None,
            });
            for i in run {
                let Some(mut inner) = self.layers[i].group else {
                    self.layers[i].group = Some(id);
                    continue;
                };
                // The layer keeps its group, and the outermost around it goes
                // into this one.
                while let Some(&at) = made.get(&inner) {
                    match self.groups[at].parent {
                        Some(parent) if parent != id => inner = parent,
                        Some(_) => break,
                        None if inner != id => {
                            self.groups[at].parent = Some(id);
                            break;
                        }
                        None => break,
                    }
                }
            }
        }
    }

    /// Takes apart the groups that `ids` cover completely. Their layers and
    /// inner groups move up one level.
    pub fn ungroup_layers(&mut self, ids: &[LayerId]) -> Result<(), String> {
        let whole = self.whole_groups(ids);
        if whole.is_empty() {
            return Err(tr("Select a whole group to ungroup it.").into());
        }
        for id in whole {
            let parent = self.group(id).and_then(|g| g.parent);
            for layer in &mut self.layers {
                if layer.group == Some(id) {
                    layer.group = parent;
                }
            }
            for group in &mut self.groups {
                if group.parent == Some(id) {
                    group.parent = parent;
                }
            }
            self.groups.retain(|g| g.id != id);
        }
        self.tidy_groups();
        Ok(())
    }

    /// Moves a whole group so that it starts at `to`, counted from the bottom
    /// among the layers outside it.
    pub fn move_group(&mut self, id: GroupId, to: usize) {
        let members = self.group_members(id);
        let (block, mut rest): (Vec<Layer>, Vec<Layer>) = std::mem::take(&mut self.layers)
            .into_iter()
            .partition(|l| members.contains(&l.id));
        let to = to.min(rest.len());
        rest.splice(to..to, block);
        self.layers = rest;
        self.tidy_groups();
    }

    /// Restores what every group relies on: no missing or empty groups, and
    /// each group's layers next to each other, where its lowest one is.
    pub fn tidy_groups(&mut self) {
        if self.groups.is_empty() && self.layers.iter().all(|l| l.group.is_none()) {
            return;
        }
        let used: BTreeSet<GroupId> = self
            .layers
            .iter()
            .flat_map(|l| self.group_chain(l.group))
            .collect();
        self.groups.retain(|g| used.contains(&g.id));
        for layer in &mut self.layers {
            layer.group = layer.group.filter(|g| used.contains(g));
        }

        let paths: Vec<Vec<GroupId>> = self
            .layers
            .iter()
            .map(|l| self.group_chain(l.group))
            .collect();
        let mut lowest: BTreeMap<GroupId, usize> = BTreeMap::new();
        for (i, path) in paths.iter().enumerate() {
            for group in path {
                lowest.entry(*group).or_insert(i);
            }
        }
        // Sorting by where each enclosing group starts keeps members together.
        let mut order: Vec<(Vec<usize>, Layer)> = std::mem::take(&mut self.layers)
            .into_iter()
            .zip(paths)
            .enumerate()
            .map(|(i, (layer, path))| {
                let mut key: Vec<usize> = path.iter().map(|g| lowest[g]).collect();
                key.push(i);
                (key, layer)
            })
            .collect();
        order.sort_by(|a, b| a.0.cmp(&b.0));
        self.layers = order.into_iter().map(|(_, l)| l).collect();
    }

    /// Moves layers, or groups covered completely, among their neighbours in
    /// the same group: one step, or all the way, up or down.
    pub fn reorder(&mut self, ids: &[LayerId], up: bool, all_the_way: bool) {
        self.tidy_groups();
        let whole = self.whole_groups(ids);
        let paths: Vec<Vec<GroupId>> = self
            .layers
            .iter()
            .map(|l| self.group_chain(l.group))
            .collect();
        let mut tree: Vec<Node> = Vec::new();
        for (layer, path) in std::mem::take(&mut self.layers).into_iter().zip(paths) {
            let mut level = &mut tree;
            for group in path {
                if !matches!(level.last(), Some(Node::Group(g, _)) if *g == group) {
                    level.push(Node::Group(group, Vec::new()));
                }
                let Some(Node::Group(_, children)) = level.last_mut() else {
                    unreachable!("just pushed");
                };
                level = children;
            }
            level.push(Node::Layer(Box::new(layer)));
        }
        arrange(&mut tree, ids, &whole, up, all_the_way);
        for node in tree {
            node.flatten(&mut self.layers);
        }
    }

    /// For pasting: new copies of the groups a clip holds completely. Returns
    /// which group each id in the clip stands for here.
    pub(crate) fn adopt_groups(
        &mut self,
        groups: &[(Group, bool)],
    ) -> BTreeMap<GroupId, Option<GroupId>> {
        let mut here = BTreeMap::new();
        for (group, whole) in groups {
            let id = if *whole {
                Some(self.take_id())
            } else {
                // A copy of part of a group stays in it, if it is still there.
                self.group(group.id)
                    .filter(|g| g.name == group.name)
                    .map(|g| g.id)
            };
            here.insert(group.id, id);
        }
        for (group, whole) in groups {
            if let (true, Some(id)) = (*whole, here[&group.id]) {
                let parent = group.parent.and_then(|p| here.get(&p).copied().flatten());
                self.groups.push(Group {
                    id,
                    name: group.name.clone(),
                    parent,
                    chart: group.chart.clone(),
                    table: group.table.clone(),
                    auto: group.auto.clone(),
                });
            }
        }
        here
    }
}

fn selected(node: &Node, ids: &[LayerId], whole: &[GroupId]) -> bool {
    match node {
        Node::Layer(l) => ids.contains(&l.id),
        Node::Group(g, _) => whole.contains(g),
    }
}

fn arrange(nodes: &mut [Node], ids: &[LayerId], whole: &[GroupId], up: bool, all_the_way: bool) {
    if all_the_way {
        // A stable sort keeps the selected ones in their order.
        nodes.sort_by_key(|n| selected(n, ids, whole) == up);
    } else {
        let n = nodes.len();
        for step in 1..n {
            let i = if up { n - 1 - step } else { step };
            let j = if up { i + 1 } else { i - 1 };
            if selected(&nodes[i], ids, whole) && !selected(&nodes[j], ids, whole) {
                nodes.swap(i, j);
            }
        }
    }
    for node in nodes {
        if let Node::Group(g, children) = node
            && !whole.contains(g)
        {
            arrange(children, ids, whole, up, all_the_way);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{Command, Target};
    use crate::geom::Rect;
    use crate::model::{LayerKind, Scope};
    use crate::props::Props;

    fn doc(n: usize) -> (Document, Vec<LayerId>) {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let ids = (0..n)
            .map(|i| {
                let at = Rect::new(i as f32 * 100.0, 0.0, 80.0, 80.0);
                doc.add_layer(LayerKind::Rect, feed, at, Props::default())
            })
            .collect();
        (doc, ids)
    }

    fn order(doc: &Document) -> Vec<LayerId> {
        doc.layers.iter().map(|l| l.id).collect()
    }

    fn run(doc: &mut Document, command: Command) -> Vec<u64> {
        let target = Target {
            format: doc.formats[0].id,
            scope: Scope::All,
        };
        command.apply(doc, target).unwrap()
    }

    #[test]
    fn members_are_gathered_under_the_topmost_one_and_can_be_nested() {
        let (mut doc, l) = doc(5);
        let inner = run(
            &mut doc,
            Command::Group {
                ids: vec![l[0], l[2]],
            },
        )[0];
        assert_eq!(order(&doc), vec![l[1], l[0], l[2], l[3], l[4]]);
        let outer = doc.group_layers(&[l[0], l[2], l[4]]).unwrap();
        assert_eq!(order(&doc), vec![l[1], l[3], l[0], l[2], l[4]]);
        assert_eq!(doc.group_path(l[0]), vec![outer, inner]);
        assert_eq!(doc.group_path(l[4]), vec![outer]);
        assert_eq!(doc.group_members(outer), vec![l[0], l[2], l[4]]);

        doc.ungroup_layers(&doc.group_members(outer)).unwrap();
        assert_eq!(doc.group_path(l[0]), vec![inner]);
        assert!(doc.group_path(l[4]).is_empty());
        assert!(doc.ungroup_layers(&[l[4]]).is_err());
    }

    #[test]
    fn a_group_moves_as_one_and_members_move_inside_it() {
        let (mut doc, l) = doc(4);
        doc.group_layers(&[l[1], l[2]]).unwrap();
        doc.reorder(&[l[0]], true, false);
        assert_eq!(order(&doc), vec![l[1], l[2], l[0], l[3]]);
        doc.reorder(&[l[1], l[2]], true, true);
        assert_eq!(order(&doc), vec![l[0], l[3], l[1], l[2]]);
        doc.reorder(&[l[2]], false, true);
        assert_eq!(order(&doc), vec![l[0], l[3], l[2], l[1]]);
    }

    #[test]
    fn a_copy_of_a_group_is_a_new_group_and_a_copy_of_a_member_stays_in() {
        let (mut doc, l) = doc(3);
        let group = doc.group_layers(&[l[0], l[1]]).unwrap();
        let copies = run(
            &mut doc,
            Command::Duplicate {
                ids: vec![l[0], l[1]],
                offset: 24.0,
            },
        );
        let new = doc.group_path(copies[0]);
        assert_eq!(new.len(), 1);
        assert_ne!(new[0], group);
        assert_eq!(doc.group_path(copies[1]), new);

        let one = run(
            &mut doc,
            Command::Duplicate {
                ids: vec![l[0]],
                offset: 24.0,
            },
        )[0];
        assert_eq!(doc.group_path(one), vec![group]);
        // It joins its group, right above the layer it copies.
        assert_eq!(&order(&doc)[..3], &[l[0], one, l[1]]);
    }

    #[test]
    fn a_copy_lands_above_its_original_and_what_is_clipped_to_it() {
        let (mut doc, l) = doc(4);
        let copy = |doc: &mut Document, ids: &[LayerId]| {
            run(
                doc,
                Command::Duplicate {
                    ids: ids.to_vec(),
                    offset: 24.0,
                },
            )
        };
        let one = copy(&mut doc, &[l[0]])[0];
        assert_eq!(order(&doc), vec![l[0], one, l[1], l[2], l[3]]);
        // Two copies stay in their order, above the upper original.
        let two = copy(&mut doc, &[l[2], l[1]]);
        assert_eq!(
            order(&doc),
            vec![l[0], one, l[1], l[2], two[0], two[1], l[3]]
        );
        doc.layer_mut(l[1]).unwrap().clipped = true;
        let base = copy(&mut doc, &[one])[0];
        assert_eq!(&order(&doc)[..4], &[l[0], one, l[1], base]);
    }

    #[test]
    fn deleting_the_members_removes_the_group_and_files_keep_it() {
        let (mut doc, l) = doc(3);
        let group = doc.group_layers(&[l[0], l[1]]).unwrap();
        let back = crate::io::from_json(&crate::io::to_json(&doc).unwrap()).unwrap();
        assert_eq!(back.group_path(l[1]), vec![group]);
        run(
            &mut doc,
            Command::Delete {
                ids: vec![l[0], l[1]],
            },
        );
        assert!(doc.groups.is_empty());
        let json = crate::io::to_json(&doc).unwrap();
        assert!(!json.contains("group"));
    }

    #[test]
    fn a_mask_does_not_reach_into_another_group() {
        let (mut doc, l) = doc(2);
        doc.set_clipped(&[l[1]], true).unwrap();
        assert_eq!(doc.clip_base(1), Some(0));
        doc.group_layers(&[l[1]]).unwrap();
        assert_eq!(doc.clip_base(1), None);
    }

    #[test]
    fn groups_read_from_a_file_are_nested_in_one_go() {
        let (mut doc, ids) = doc(5);
        doc.group_runs(vec![
            ("inner".into(), 1..3),
            ("other".into(), 3..5),
            ("outer".into(), 0..5),
        ]);
        let [inner, other, outer] = [0, 1, 2].map(|i| doc.groups[i].id);
        assert_eq!(doc.groups[0].parent, Some(outer));
        assert_eq!(doc.groups[1].parent, Some(outer));
        assert_eq!(doc.groups[2].parent, None);
        let of = |i: usize| doc.layer(ids[i]).and_then(|l| l.group);
        assert_eq!(
            [of(0), of(1), of(2), of(3), of(4)],
            [outer, inner, inner, other, other].map(Some)
        );
    }
}
