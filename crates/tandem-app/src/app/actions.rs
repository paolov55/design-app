//! What menu items and buttons do.

use eframe::egui::{self};
use tandem_core::render::render_format;
use tandem_core::{Command, Scope, Value};
use tandem_i18n::{tr, trf};

use super::workspace::Part;
use crate::editor::Editor;
use crate::panels::{Action, TextStyle};

use super::*;

impl TandemApp {
    pub(super) fn run(&mut self, ctx: &egui::Context, action: Action) {
        match action {
            Action::New => self.request_leave(ctx, Leaving::New),
            Action::NewFromTemplate => {
                self.canvas.finish_text_editing(&mut self.editor);
                self.templates = Some(templates::Picker::open(ctx));
            }
            Action::Open => self.request_leave(ctx, Leaving::Open),
            Action::OpenSample => self.request_leave(ctx, Leaving::Sample),
            Action::OpenRecent(at) => self.open_recent(ctx, at),
            Action::ClearRecent => self.recent.clear(),
            Action::Quit => self.request_leave(ctx, Leaving::Quit),
            Action::Save => {
                self.save(false);
            }
            Action::SaveAs => {
                self.save(true);
            }
            Action::PlaceImage => self.pick_and_place(ctx),
            Action::SaveBrand => self.save_brand(),
            Action::ExportSpreadsheet => self.pick_spreadsheet(),
            Action::Package => self.pick_package_folder(),
            Action::OpenBrand => self.pick_brand_file(),
            Action::ReplaceImage => self.replace_image(),
            Action::ContentAwareFill => self.editor.content_aware_fill(),
            Action::RemoveObject => self.editor.removal_asked = true,
            Action::MaskToSelection => self.editor.mask_to_area(),
            Action::PatternPicture => {
                if let Some((path, data)) = self.pick_image() {
                    let picture = data.as_deref().ok().map(linked::key);
                    let name = files::file_name(&path);
                    match data.and_then(|data| self.editor.pattern_from_file(&name, data)) {
                        Ok(_) => {
                            if let Some(picture) = picture {
                                self.links.add(picture, &path);
                            }
                        }
                        Err(error) => self.editor.say(error),
                    }
                }
            }
            Action::Image(op) => self.editor.image_op(op),
            Action::NewPaintLayer => {
                if self.editor.add_paint_layer().is_some() {
                    self.editor.tool = crate::editor::Tool::Brush;
                }
            }
            Action::Filter(filter) => self.editor.add_filter(filter),
            Action::NewAdjustmentLayer(filter) => self.editor.add_adjustment_layer(filter),
            Action::ExportAll => self.open_export(None),
            Action::ExportFormat(id) => self.open_export(Some(id)),
            Action::ExportAgain => self.export_again(ctx),
            Action::ExportPreset(at) => self.export_preset(ctx, at),
            Action::ExportSelection(file) => self.export_selection(ctx, file),
            Action::Undo => self.editor.undo(),
            Action::Redo => self.editor.redo(),
            Action::CopyPicture => self.copy_picture(ctx),
            Action::Copy => {
                if self.editor.copy() {
                    ctx.copy_text(CLIPBOARD_MARKER.into());
                }
            }
            Action::Cut => {
                if self.editor.copy() {
                    ctx.copy_text(CLIPBOARD_MARKER.into());
                    self.editor.delete_selected();
                }
            }
            Action::Paste => self.editor.paste(false),
            // Copied layers come back as `Action::Paste`; anything else arrives
            // as pasted text or a picture.
            Action::PasteClipboard => ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste),
            Action::PasteInPlace => self.editor.paste(true),
            Action::CopyStyle => self.editor.copy_style(),
            Action::PasteStyle => self.editor.paste_style(),
            Action::PasteFront => self.editor.paste_beside(true),
            Action::PasteBack => self.editor.paste_beside(false),
            Action::Duplicate => self.editor.duplicate(),
            Action::LayerViaCut => {
                if !self.editor.cut_selection_to_layer() {
                    self.editor.say("Select part of a picture first (W).");
                }
            }
            Action::LayerViaCopy => {
                if !self.editor.copy_selection_to_layer() {
                    self.editor.duplicate();
                }
            }
            Action::Delete => self.editor.delete_selected(),
            Action::FillSelection => {
                if !self.editor.fill_selection() {
                    self.editor.say("Select part of a picture first (W).");
                }
            }
            Action::Clear => {
                if !self.editor.clear_selection() {
                    self.editor.delete_selected();
                }
            }
            Action::SelectAll => self.editor.select_all(),
            Action::CropToSelection => {
                if !self.editor.crop_to_selection() {
                    self.editor.say("Select the part to keep first.");
                }
            }
            Action::DistortPicture => {
                if !self.editor.distort_picture() {
                    self.editor.say(tr("Select a picture first."));
                }
            }
            Action::SelectSubject => {
                if !self.editor.select_subject() {
                    self.editor.say(tr("Select a picture first."));
                }
            }
            Action::SelectSame(what) => self.editor.select_same(what),
            // A part of a picture is let go of first, as with Esc.
            Action::Deselect => {
                let part = self.editor.area.as_ref();
                if part.is_some_and(|a| self.editor.selection.contains(&a.layer)) {
                    self.editor.deselect_area();
                } else {
                    self.editor.selection.clear();
                    self.editor.entered = None;
                }
            }
            Action::Effect(which) => panels::toggle_effect(&mut self.editor, which),
            Action::Reselect => self.editor.reselect_area(),
            Action::SelectInverse => self.editor.invert_area(),
            Action::SelectStep { up } => self.editor.step_selection(up),
            Action::SelectLayer(id) => self.editor.selection = self.editor.pick(id, true),
            Action::TextList(list) => {
                self.editor.set_selected(Value::List(list));
                self.editor.commit();
            }
            Action::ToggleFeature(feature) => self.editor.toggle_feature(feature),
            Action::TextWrap(on) => self.editor.set_text_wrap(on),
            Action::ThreeD(on) => self.editor.set_three_d(on),
            Action::ChangeCase(case) => self.editor.change_case(case),
            Action::TextStyle(style) => self.toggle_style(match style {
                TextStyle::Bold => Value::Bold,
                TextStyle::Italic => Value::Italic,
                TextStyle::Underline => Value::Underline,
                TextStyle::Strikethrough => Value::Strikethrough,
            }),
            Action::TextSize(step) => self.editor.step_font_size(step),
            Action::TextAlign(align) => {
                self.editor.set_selected(Value::Align(align));
                self.editor.commit();
            }
            Action::TextValign(valign) => {
                self.editor.set_selected(Value::Valign(valign));
                self.editor.commit();
            }
            Action::Forward => self.editor.reorder(true, false),
            Action::Backward => self.editor.reorder(false, false),
            Action::Front => self.editor.reorder(true, true),
            Action::Back => self.editor.reorder(false, true),
            Action::Hide => self.editor.toggle_hidden(),
            Action::Lock => self.editor.toggle_locked(),
            Action::UnlockAll => self.editor.unlock_all(),
            Action::ShowAll => self.editor.show_all(),
            Action::Group => self.editor.group_selected(),
            Action::SaveToLibrary => self.panels.library.save_selection(&mut self.editor),
            Action::MakeSymbol => self.editor.make_symbol(),
            Action::Ungroup => self.editor.ungroup_selected(),
            Action::ConvertToPath => self.editor.convert_selected_to_path(),
            Action::Distort(op) => self.open_distort(op),
            Action::TransformEach => self.open_transform_each(),
            Action::Chart => self.open_chart(),
            Action::EditChart => self.open_edit_chart(),
            Action::Table => self.open_table(),
            Action::EditTable => self.open_edit_table(),
            Action::AutoLayout => {
                if let Err(error) = self.editor.add_auto_layout() {
                    self.editor.say(error);
                }
            }
            Action::RemoveAutoLayout => {
                if let Some(group) = self.editor.selected_stack()
                    && let Err(error) = self.editor.set_stack(group, None)
                {
                    self.editor.say(error);
                }
                self.editor.commit();
            }
            Action::Slide(step) => self.canvas.change_slide(&mut self.editor, step),
            Action::Qr => self.open_qr(),
            Action::EditQr => self.open_edit_qr(),
            Action::FitIntoShape => self.editor.fit_into_top_shape(),
            Action::Combine(op) => self.editor.combine_selected(op),
            Action::Reshape(op) => self.editor.reshape_selected(op),
            Action::Warp(shape) => self.editor.warp_selected(shape),
            Action::Blend => self.editor.blend_selected(),
            Action::Trace(trace) => self.editor.trace_selected(trace),
            Action::Join => self.editor.join_selected(),
            Action::Align(how) => {
                if !self.canvas.align_points(&mut self.editor, how) {
                    self.editor.align(how);
                }
            }
            Action::CompoundPath => self.editor.make_compound(),
            Action::ReleaseCompoundPath => self.editor.release_compound(),
            Action::CutPoints => self.canvas.cut_points(&mut self.editor),
            Action::Repeat(pattern) => self.editor.repeat_selected(pattern),
            Action::TextOnPath => self.editor.put_text_on_path(),
            Action::ReleaseTextPath => self.editor.release_text_from_path(),
            Action::TextInShape => self.editor.put_text_in_shape(),
            Action::ReleaseTextShape => self.editor.release_text_from_shape(),
            Action::ClipMask => self.editor.set_clipped(true),
            Action::ReleaseMask => self.editor.set_clipped(false),
            Action::ToggleMask => self.editor.toggle_clipped(),
            Action::Flip { horizontal } => self.editor.flip(horizontal),
            Action::Distribute(axis) => self.editor.distribute(axis),
            Action::ResetToShared => self.editor.reset_selected(),
            Action::ApplyToAll => self.editor.apply_selected_to_all(),
            Action::ToggleScope => self.toggle_scope(),
            Action::ZoomIn => self.canvas.zoom_about(&self.editor.doc, 1.25, None),
            Action::ZoomOut => self.canvas.zoom_about(&self.editor.doc, 0.8, None),
            Action::Zoom100 => self.canvas.zoom_to = Some(1.0 / ctx.pixels_per_point()),
            Action::FitAll => self.canvas.fit_requested = true,
            Action::FitSelection => self.canvas.fit_selection_requested = true,
            Action::HandleComments => self.ai.handle_comments(ctx),
            Action::ToggleComments => {
                self.canvas.show_comments = !self.canvas.show_comments;
            }
            Action::KeepNewLayersHere => self.editor.keep_new_layers_here(),
            Action::ToggleSafeZones => {
                self.canvas.show_safe_zones = !self.canvas.show_safe_zones;
            }
            Action::ToggleSnapping => self.canvas.snapping = !self.canvas.snapping,
            Action::Language(choice) => crate::language::choose(choice),
            Action::ToggleUpdateCheck => {
                crate::updates::set_enabled(!crate::updates::enabled());
            }
            Action::FindReplace => {
                self.canvas.finish_text_editing(&mut self.editor);
                self.find_replace.open = true;
            }
            Action::CloseTab => self.request_leave(ctx, Leaving::CloseTab),
            Action::NextTab => self.step_tab(true),
            Action::PreviousTab => self.step_tab(false),
            // With its panel away, asking for the history brings both back.
            Action::ToggleHistory => {
                if self.show_panels && self.workspaces.layout().layers {
                    self.panels.toggle_history();
                } else {
                    if !self.workspaces.layout().layers {
                        self.workspaces.toggle(Part::Layers, self.show_panels);
                    }
                    self.show_panels = true;
                    self.panels.show_history(true);
                }
            }
            Action::ToggleRulers => self.canvas.show_rulers = !self.canvas.show_rulers,
            Action::ToggleOutlineView => self.canvas.outline_view = !self.canvas.outline_view,
            Action::ToggleGuides => self.canvas.show_guides = !self.canvas.show_guides,
            Action::LockGuides => self.canvas.lock_guides = !self.canvas.lock_guides,
            Action::ClearGuides => {
                self.editor.run_step([Command::ClearGuides]);
            }
            Action::ToggleGrid => self.toggle_grid(),
            Action::ApplyLook(at) => self.editor.apply_look(at),
            Action::SaveLook => self.look_name = Some(String::new()),
            Action::DeleteLook(at) => self.editor.delete_look(at),
            Action::CopyAdjustments => self.editor.copy_adjustments(),
            Action::PasteAdjustments => self.editor.paste_adjustments(),
            Action::GridSettings => {
                self.show_grid();
                self.grid_open = true;
            }
            Action::TogglePanels => self.show_panels = !self.show_panels,
            Action::InterfaceSize(percent) => crate::interface_size::choose(ctx, percent),
            Action::RenameLayers => self.rename.open = !self.editor.selection.is_empty(),
            Action::Preview => {
                self.editor.commit();
                self.preview.open = true;
            }
            Action::Versions => {
                self.editor.commit();
                self.versions.open = true;
            }
            Action::LabelColor(label) => {
                let ids = self.editor.selection.clone();
                if !ids.is_empty() {
                    self.editor.run_step([Command::SetLabel { ids, label }]);
                }
            }
            Action::TogglePart(part) => {
                self.workspaces.toggle(part, self.show_panels);
                self.show_panels = true;
            }
            Action::Workspace(which) => {
                let layout = self.workspaces.choose(which);
                self.panels.show_history(layout.history);
                self.show_panels = true;
            }
            Action::SaveWorkspace => self.workspaces.start_naming(),
            Action::DeleteWorkspace(at) => self.workspaces.delete(at),
            Action::Guide => self.guide.show_again(),
            Action::HowTo => self.help = Some(Default::default()),
            Action::Shortcuts => self.shortcuts_open = true,
            Action::ChangeShortcuts => self.change_keys = Some(Default::default()),
            Action::SearchCommands => self.search = Some(panels::Search::default()),
            Action::Assistant => self.ai.open = !self.ai.open,
            Action::CustomFormat => {
                self.custom_format = Some(CustomFormat {
                    name: tr("Custom").into(),
                    width: 1080,
                    height: 1080,
                });
            }
        }
    }

    /// Puts the format being worked on onto the clipboard as a picture, to
    /// paste into a chat or another app.
    fn copy_picture(&mut self, ctx: &egui::Context) {
        self.canvas.finish_text_editing(&mut self.editor);
        self.editor.commit();
        let message = match picture_of(&mut self.editor) {
            Some((name, picture)) => {
                let [width, height] = picture.resolution();
                ctx.copy_image(picture);
                trf!(
                    "Copied {name} as a picture, {width} × {height}",
                    name,
                    width,
                    height
                )
            }
            None => tr("This format is too large to copy.").into(),
        };
        self.editor.say(message);
    }

    pub(super) fn toggle_scope(&mut self) {
        self.editor.commit();
        self.editor.scope = match self.editor.scope {
            Scope::All => Scope::Format,
            Scope::Format => Scope::All,
        };
        self.editor.status = None;
    }

    pub(super) fn next_format(&mut self, step: isize) {
        let formats = &self.editor.doc.formats;
        let at = formats
            .iter()
            .position(|f| f.id == self.editor.active)
            .unwrap_or(0);
        let next = (at as isize + step).rem_euclid(formats.len() as isize) as usize;
        self.editor.active = formats[next].id;
    }
}

/// The format being worked on and how it looks, at its own size.
fn picture_of(editor: &mut Editor) -> Option<(String, egui::ColorImage)> {
    let format = editor.doc.format(editor.active)?;
    let (id, name) = (format.id, format.name.clone());
    let pixels = render_format(&editor.doc, id, &mut editor.text, 1.0)?;
    let size = [pixels.width() as usize, pixels.height() as usize];
    let picture = egui::ColorImage::from_rgba_premultiplied(size, pixels.data());
    Some((name, picture))
}

#[cfg(test)]
mod tests {
    use tandem_core::TextEngine;

    use super::*;
    use crate::sample;

    #[test]
    fn the_copied_picture_is_the_active_format_at_full_size() {
        let mut editor = Editor::new(sample::document(), TextEngine::bundled_only());
        editor.active = editor.doc.formats[1].id;
        let (name, picture) = picture_of(&mut editor).unwrap();
        assert_eq!(name, "Story");
        assert_eq!(picture.resolution(), [1080, 1920]);
        // The background is there, not just the layers.
        assert_eq!(picture.pixels()[0].a(), 255);
    }
}
