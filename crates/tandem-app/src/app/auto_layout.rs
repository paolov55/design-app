//! Auto layout from the menu and the side panel.

use std::collections::BTreeMap;

use tandem_core::autolayout::{Direction, Stack};
use tandem_core::{Command, FormatId, GroupId, LayerId, LayerKind, Rect};
use tandem_i18n::tr;

impl crate::editor::Editor {
    /// The group the selection is, with auto layout or ready for it: the
    /// innermost stacked group around all of it, or else the group it covers.
    pub(crate) fn selected_stack(&self) -> Option<GroupId> {
        let first = self.doc.group_path(*self.selection.first()?);
        let around = |group: &GroupId| {
            let inside = |id: &_| self.doc.group_path(*id).contains(group);
            self.selection.iter().all(inside)
        };
        let stacked = |group: &GroupId| {
            let group = self.doc.group(*group);
            group.is_some_and(|g| g.auto.is_some())
        };
        let found = first.iter().rev().find(|g| around(g) && stacked(g));
        found.copied().or_else(|| {
            let whole = self.doc.whole_groups(&self.selection);
            let [group] = whole[..] else {
                return None;
            };
            around(&group).then_some(group)
        })
    }

    /// Where a member being dragged would go, as a line across its stack, in
    /// pixels of `format`. Nothing when the drag moves a whole stack.
    pub(crate) fn drop_line(&mut self, format: FormatId) -> Option<[(f32, f32); 2]> {
        let path = self.doc.group_path(*self.selection.first()?);
        // The innermost stack that the drag takes only a part of.
        let (group, stack, framed, members) = path.into_iter().rev().find_map(|group| {
            let (stack, framed) = self.doc.auto_layout_in(group, format)?;
            let members = self.doc.group_members(group);
            let part = !members.iter().all(|id| self.selection.contains(id));
            part.then_some((group, stack, framed, members))
        })?;
        let back = usize::from(framed);
        if framed && self.selection.contains(members.first()?) {
            return None;
        }
        let row = stack.direction == Direction::Row;
        // Each thing that is stacked, a layer or a group inside, as its start
        // and end along the stack and across it, and whether it is dragged.
        let mut units: BTreeMap<(Option<GroupId>, LayerId), ([f32; 4], bool)> = BTreeMap::new();
        for &id in &members[back..] {
            let shown = self.doc.layer(id);
            if !shown.is_some_and(|l| l.props(format).visible) {
                continue;
            }
            let Some(r) = self.bounds(id, format) else {
                continue;
            };
            let chain = self.doc.group_path(id);
            let at = chain.iter().position(|&g| g == group);
            let inner = at.and_then(|at| chain.get(at + 1).copied());
            let of = (inner, if inner.is_some() { 0 } else { id });
            let Rect { x, y, w, h } = r;
            let span = if row {
                [x, x + w, y, y + h]
            } else {
                [y, y + h, x, x + w]
            };
            let unit = units.entry(of).or_insert((span, false));
            let s = &mut unit.0;
            *s = [
                s[0].min(span[0]),
                s[1].max(span[1]),
                s[2].min(span[2]),
                s[3].max(span[3]),
            ];
            unit.1 |= self.selection.contains(&id);
        }
        let middle = |s: &[f32; 4]| s[0] + s[1];
        let held = units
            .values()
            .filter(|u| u.1)
            .map(|u| middle(&u.0))
            .next()?;
        let mut others: Vec<[f32; 4]> = units.values().filter(|u| !u.1).map(|u| u.0).collect();
        others.sort_by(|a, b| middle(a).total_cmp(&middle(b)));
        let next = others.iter().position(|s| middle(s) > held);
        let half = stack.gap.max(0.0) / 2.0;
        let along = match next {
            Some(0) => others.first()?[0] - half,
            Some(i) => (others[i - 1][1] + others[i][0]) / 2.0,
            None => others.last()?[1] + half,
        };
        let low = others.iter().map(|s| s[2]).fold(f32::MAX, f32::min);
        let high = others.iter().map(|s| s[3]).fold(f32::MIN, f32::max);
        Some(if row {
            [(along, low), (along, high)]
        } else {
            [(low, along), (high, along)]
        })
    }

    pub(crate) fn can_auto_layout(&self) -> bool {
        match self.selection[..] {
            [] => false,
            [one] => self
                .doc
                .layer(one)
                .is_some_and(|l| l.kind == LayerKind::Text || self.selected_stack().is_some()),
            _ => true,
        }
    }

    /// Gives the selection auto layout, as it is arranged now: grouping it
    /// first if need be, and putting a single text on a button.
    pub(crate) fn add_auto_layout(&mut self) -> Result<(), String> {
        self.commit();
        let before = self.selection.clone();
        let done = self.try_auto_layout();
        if done.is_err() {
            self.cancel();
            self.selection = before;
        }
        self.commit();
        done
    }

    fn try_auto_layout(&mut self) -> Result<(), String> {
        let target = self.target();
        let format = self.active;
        if let [one] = self.selection[..]
            && self.selected_stack().is_none()
        {
            let back = self.change(|doc, _| doc.add_backing(one, format))?;
            self.selection = vec![back, one];
        }
        let group = match self.selected_stack() {
            Some(group) => group,
            None => {
                let ids = self.selection.clone();
                let group = Command::Group { ids };
                self.change(|doc, _| group.apply(doc, target))?;
                self.selected_stack()
                    .ok_or_else(|| tr("Select the layers to group first.").to_string())?
            }
        };
        let Some((stack, _)) = self.doc.suggest_stack(group, format) else {
            return Err(tr("There is no group to lay out.").into());
        };
        self.set_stack(group, Some(stack))?;
        self.selection = self.doc.group_members(group);
        Ok(())
    }

    /// Changes or removes the auto layout of a group, in all formats or this
    /// one as the toolbar says. Lengths are pixels of the active format.
    pub(crate) fn set_stack(
        &mut self,
        group: GroupId,
        layout: Option<Stack>,
    ) -> Result<(), String> {
        let target = self.target();
        let command = Command::SetAutoLayout { group, layout };
        self.change(|doc, _| command.apply(doc, target))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::Editor;
    use tandem_core::Rect;
    use tandem_core::props::Props;

    #[test]
    fn a_text_becomes_a_button_in_one_step() {
        let doc = tandem_core::Document::new_social();
        let mut editor = Editor::new(doc, tandem_core::TextEngine::bundled_only());
        editor.active = editor.doc.formats[0].id;
        let props = Props {
            text: "Shop now".into(),
            ..Props::default()
        };
        let rect = Rect::new(240.0, 600.0, 600.0, 80.0);
        let text = editor.add_layer(LayerKind::Text, rect, props).unwrap();
        editor.commit();
        editor.selection = vec![text];
        assert!(editor.can_auto_layout());
        let before = editor.doc.layers.len();
        editor.add_auto_layout().unwrap();
        assert_eq!(editor.doc.layers.len(), before + 1);
        assert_eq!(editor.selection.len(), 2);
        let group = editor.selected_stack().unwrap();
        let (stack, framed) = editor.doc.auto_layout_in(group, editor.active).unwrap();
        assert!(framed && stack.hug);
        // The words are on top of their background.
        assert_eq!(editor.doc.group_members(group).last(), Some(&text));
        editor.undo();
        assert_eq!(editor.doc.layers.len(), before);
        assert!(editor.doc.groups.is_empty());
    }

    #[test]
    fn a_dragged_member_shows_where_it_would_go() {
        let doc = tandem_core::Document::new_social();
        let mut editor = Editor::new(doc, tandem_core::TextEngine::bundled_only());
        editor.active = editor.doc.formats[0].id;
        let format = editor.active;
        let ids: Vec<LayerId> = [100.0, 300.0, 500.0]
            .into_iter()
            .map(|y| {
                let rect = Rect::new(100.0, y, 200.0, 100.0);
                let added = editor.add_layer(LayerKind::Rect, rect, Props::default());
                added.unwrap()
            })
            .collect();
        editor.commit();
        editor.selection = ids.clone();
        editor.add_auto_layout().unwrap();
        // All of the stack selected: a drag moves it whole.
        assert_eq!(editor.drop_line(format), None);
        // The top one, where it is, would stay at the top.
        editor.selection = vec![ids[0]];
        let [from, to] = editor.drop_line(format).unwrap();
        assert_eq!((from.0, to.0), (100.0, 300.0));
        assert!(from.1 < 300.0 && from.1 == to.1, "{from:?}");
        // Held below the last one, it would go there.
        let place = editor.doc.layers[0].placements.get_mut(&format).unwrap();
        place.rect.y = 700.0;
        let [from, _] = editor.drop_line(format).unwrap();
        assert!(from.1 > 600.0, "{from:?}");
    }
}
