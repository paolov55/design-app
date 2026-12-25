//! Auto layout from the menu and the side panel.

use tandem_core::autolayout::Stack;
use tandem_core::{Command, GroupId, LayerKind};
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
}
