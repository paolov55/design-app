//! Selecting with groups.
//!
//! A click takes the whole outermost group. Entering a group (double-click or
//! Enter) makes clicks reach one level further in, as in Figma and Illustrator.

use tandem_core::{Command, GroupId, LayerId};

use crate::editor::Editor;

impl Editor {
    /// What a click on layer `id` selects. `deep` reaches the layer itself,
    /// whatever it is grouped in.
    pub fn pick(&mut self, id: LayerId, deep: bool) -> Vec<LayerId> {
        let path = self.doc.group_path(id);
        if deep {
            self.entered = path.last().copied();
            return vec![id];
        }
        // Having let go of everything is having come back out.
        if self.selection.is_empty() {
            self.entered = None;
        }
        // Stay as far inside as the layer shares with the entered group.
        let inside = self.doc.group_chain(self.entered);
        let depth = inside.iter().zip(&path).take_while(|(a, b)| a == b).count();
        self.entered = depth.checked_sub(1).map(|i| inside[i]);
        match path.get(depth) {
            Some(group) => self.doc.group_members(*group),
            None => vec![id],
        }
    }

    /// Photoshop's Alt+] and Alt+[: selects the next layer up or down that can
    /// be picked in the active format, going round at the ends.
    pub fn step_selection(&mut self, up: bool) {
        let ids: Vec<LayerId> = self
            .doc
            .layers
            .iter()
            .filter(|l| !l.locked && l.props(self.active).visible)
            .map(|l| l.id)
            .collect();
        let len = ids.len();
        if len == 0 {
            return;
        }
        // From the selection's outer edge in the direction of travel.
        let held = |id: &LayerId| self.selection.contains(id);
        let at = if up {
            ids.iter().rposition(held)
        } else {
            ids.iter().position(held)
        };
        let next = match (at, up) {
            (Some(at), true) => (at + 1) % len,
            (Some(at), false) => (at + len - 1) % len,
            (None, true) => 0,
            (None, false) => len - 1,
        };
        self.selection = self.pick(ids[next], true);
    }

    /// The group that the selection is exactly, if it is one.
    pub fn selected_group(&self) -> Option<GroupId> {
        match self.doc.whole_groups(&self.selection)[..] {
            [group] if self.doc.group_members(group).len() == self.selection.len() => Some(group),
            _ => None,
        }
    }

    /// Goes one level into the selected group, at the layer `id` if given.
    /// Returns false when the selection is not a group.
    pub fn enter_group(&mut self, id: Option<LayerId>) -> bool {
        let Some(group) = self.selected_group() else {
            return false;
        };
        let top = self.doc.group_members(group).pop();
        let Some(inner) = id.filter(|i| self.selection.contains(i)).or(top) else {
            return false;
        };
        self.entered = Some(group);
        self.selection = self.pick(inner, false);
        true
    }

    /// Selects the group around the selection.
    pub fn leave_group(&mut self) {
        let Some(first) = self.selection.first().copied() else {
            return;
        };
        let path = self.doc.group_path(first);
        // The innermost group that holds more than what is selected now.
        let around = path
            .iter()
            .rev()
            .find(|g| self.doc.group_members(**g).len() > self.selection.len())
            .or_else(|| path.last());
        if let Some(group) = around.copied() {
            self.selection = self.doc.group_members(group);
            self.entered = self.doc.group(group).and_then(|g| g.parent);
        }
    }

    pub fn group_selected(&mut self) {
        if self.selection.is_empty() {
            self.say("Select the layers to group first.");
            return;
        }
        let ids = self.selection.clone();
        if !self.run_step([Command::Group { ids }]).is_empty() {
            self.note_shared_only("Grouping");
        }
    }

    pub fn ungroup_selected(&mut self) {
        if self.doc.whole_groups(&self.selection).is_empty() {
            self.say("Select a whole group to ungroup it.");
            return;
        }
        let ids = self.selection.clone();
        self.run_step([Command::Ungroup { ids }]);
        self.entered = None;
        self.note_shared_only("Ungrouping");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::Align;
    use tandem_core::vector_tools::arrange::Axis;
    use tandem_core::{Document, LayerKind, Props, Rect, TextEngine};

    #[test]
    fn after_deselecting_a_click_takes_the_whole_group_again() {
        let mut e = Editor::new(Document::new_social(), TextEngine::bundled_only());
        let ids: Vec<LayerId> = (0..2)
            .map(|i| {
                let at = Rect::new(i as f32 * 100.0, 0.0, 80.0, 80.0);
                e.add_layer(LayerKind::Rect, at, Props::default()).unwrap()
            })
            .collect();
        e.selection = ids.clone();
        e.group_selected();
        assert!(e.enter_group(Some(ids[0])));
        assert_eq!(e.pick(ids[1], false), vec![ids[1]]);
        e.selection.clear();
        assert_eq!(e.pick(ids[1], false), ids);
    }

    #[test]
    fn spacing_keys_step_each_text_from_where_it_is() {
        let mut e = Editor::new(Document::new_social(), TextEngine::bundled_only());
        let ids: Vec<LayerId> = [1.0, 2.0]
            .into_iter()
            .map(|line_height| {
                let at = Rect::new(0.0, 0.0, 300.0, 80.0);
                let props = Props {
                    line_height,
                    ..Props::default()
                };
                e.add_layer(LayerKind::Text, at, props).unwrap()
            })
            .collect();
        e.selection = ids.clone();
        e.step_spacing(0.0, 0.1);
        let format = e.active;
        let lines: Vec<f32> = (ids.iter())
            .map(|id| e.doc.layer(*id).unwrap().props(format).line_height)
            .collect();
        assert_eq!(lines, [1.1, 2.1]);
    }

    #[test]
    fn select_all_inside_a_group_takes_the_group() {
        let mut e = Editor::new(Document::new_social(), TextEngine::bundled_only());
        let ids: Vec<LayerId> = (0..3)
            .map(|i| {
                let at = Rect::new(i as f32 * 100.0, 0.0, 80.0, 80.0);
                e.add_layer(LayerKind::Rect, at, Props::default()).unwrap()
            })
            .collect();
        e.selection = vec![ids[0], ids[1]];
        e.group_selected();
        e.select_all();
        assert_eq!(e.selection, ids);
        e.selection = e.pick(ids[0], false);
        assert!(e.enter_group(Some(ids[0])));
        e.select_all();
        assert_eq!(e.selection, vec![ids[0], ids[1]]);
        // With nothing selected there is no group to be inside.
        e.selection.clear();
        e.select_all();
        assert_eq!(e.selection, ids);
    }

    #[test]
    fn clicks_take_the_group_until_it_is_entered() {
        let mut e = Editor::new(Document::new_social(), TextEngine::bundled_only());
        let ids: Vec<LayerId> = (0..3)
            .map(|i| {
                let at = Rect::new(i as f32 * 100.0, 0.0, 80.0, 80.0);
                e.add_layer(LayerKind::Rect, at, Props::default()).unwrap()
            })
            .collect();
        e.selection = vec![ids[0], ids[1]];
        e.group_selected();
        let inner = e.selected_group().unwrap();
        e.selection = ids.clone();
        e.group_selected();
        let outer = e.selected_group().unwrap();

        assert_eq!(e.pick(ids[0], false), ids);
        assert_eq!(e.pick(ids[0], true), vec![ids[0]]);
        e.entered = None;
        e.selection = e.pick(ids[0], false);
        assert!(e.enter_group(Some(ids[0])));
        assert_eq!(e.selection, vec![ids[0], ids[1]]);
        assert_eq!(e.entered, Some(outer));
        assert!(e.enter_group(Some(ids[0])));
        assert_eq!(e.selection, vec![ids[0]]);
        assert_eq!(e.entered, Some(inner));
        // A sibling of the entered group is picked at the same level.
        assert_eq!(e.pick(ids[2], false), vec![ids[2]]);
        assert_eq!(e.entered, Some(outer));

        e.selection = vec![ids[0]];
        e.leave_group();
        assert_eq!(e.selected_group(), Some(inner));
        e.leave_group();
        assert_eq!(e.selected_group(), Some(outer));
        e.ungroup_selected();
        assert_eq!(e.selected_group(), None);
        assert_eq!(e.pick(ids[0], false), vec![ids[0], ids[1]]);
    }

    #[test]
    fn aligning_and_distributing_keep_a_group_together() {
        let mut e = Editor::new(Document::new_social(), TextEngine::bundled_only());
        let ids: Vec<LayerId> = [0.0, 100.0, 300.0, 700.0]
            .into_iter()
            .map(|x| {
                let at = Rect::new(x + 50.0, 0.0, 80.0, 80.0);
                e.add_layer(LayerKind::Rect, at, Props::default()).unwrap()
            })
            .collect();
        let format = e.active;
        let xs = |e: &mut Editor| -> Vec<f32> {
            ids.iter()
                .map(|id| e.rect(*id, format).unwrap().x)
                .collect()
        };
        e.selection = vec![ids[0], ids[1]];
        e.group_selected();

        // The group alone goes to the format's edge as a block.
        e.align(Align::Left);
        assert_eq!(xs(&mut e)[..2], [0.0, 100.0]);

        e.selection = ids.clone();
        e.distribute(Axis::Horizontal);
        let spread = xs(&mut e);
        assert_eq!(spread[1] - spread[0], 100.0);
        assert_eq!(
            spread[2] - (spread[1] + 80.0),
            spread[3] - (spread[2] + 80.0)
        );

        // Inside the group, its layers line up with each other.
        e.entered = e.doc.layer(ids[0]).unwrap().group;
        e.selection = vec![ids[0], ids[1]];
        e.align(Align::Left);
        assert_eq!(xs(&mut e)[..2], [0.0, 0.0]);
    }

    #[test]
    fn stepping_walks_the_layers_that_can_be_picked() {
        let mut e = Editor::new(Document::new_social(), TextEngine::bundled_only());
        let ids: Vec<LayerId> = (0..3)
            .map(|i| {
                let at = Rect::new(i as f32 * 100.0, 0.0, 80.0, 80.0);
                e.add_layer(LayerKind::Rect, at, Props::default()).unwrap()
            })
            .collect();
        e.selection = vec![ids[1]];
        e.toggle_locked();
        e.selection.clear();
        for (up, expected) in [(true, 0), (true, 2), (true, 0), (false, 2), (false, 0)] {
            e.step_selection(up);
            assert_eq!(e.selection, vec![ids[expected]]);
        }
    }
}
