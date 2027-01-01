//! Remove object (AI): asks before fetching the model, shows the download, runs the
//! network away from the window and adds what it drew as a step of the picture.

use super::dialog;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use eframe::egui;
use tandem_core::raster_tools::{self, Op, Step};
use tandem_core::{Asset, Command, FormatId, LayerId, photo};
use tandem_i18n::{noop, tr, trf};

use crate::model_store::{self, Failure, REMOVAL};

use super::*;

/// The picture and what is picked of it, noted when the person asked.
pub(super) struct Target {
    layer: LayerId,
    format: FormatId,
    asset: Arc<Asset>,
    redraw: raster_tools::Redraw,
}

pub(super) enum Removal {
    /// Waiting for the person to allow the download.
    Ask(Box<Target>),
    Downloading {
        target: Box<Target>,
        done: Arc<AtomicU64>,
        cancel: Arc<AtomicBool>,
        result: Receiver<Result<(), Failure>>,
    },
    Working {
        target: Box<Target>,
        result: Receiver<Result<Vec<[u8; 3]>, Failure>>,
    },
    Failed(Failure),
}

/// The size of the download, as it is told to the person.
pub fn megabytes(bytes: u64) -> String {
    format!("{} MB", (bytes + 500_000) / 1_000_000)
}

fn download(target: Box<Target>, ctx: &egui::Context) -> Removal {
    let Some(path) = model_store::path(&REMOVAL) else {
        return Removal::Failed(Failure::Disk);
    };
    let done = Arc::new(AtomicU64::new(0));
    let cancel = Arc::new(AtomicBool::new(false));
    let (send, result) = channel();
    let (count, stop, ctx) = (done.clone(), cancel.clone(), ctx.clone());
    std::thread::spawn(move || {
        let _ = send.send(model_store::fetch(&REMOVAL, &path, &count, &stop));
        ctx.request_repaint();
    });
    Removal::Downloading {
        target,
        done,
        cancel,
        result,
    }
}

fn work(target: Box<Target>, ctx: &egui::Context) -> Removal {
    let Some(path) = model_store::path(&REMOVAL) else {
        return Removal::Failed(Failure::Disk);
    };
    let (rgb, hole) = (target.redraw.rgb.clone(), target.redraw.hole.clone());
    let (send, result) = channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        // Checked again every time: the file may have changed since it was fetched.
        let drawn = model_store::read(&REMOVAL, &path)
            .and_then(|weights| inpaint_model::redraw(&weights, &rgb, &hole).ok_or(Failure::Wrong));
        let _ = send.send(drawn);
        ctx.request_repaint();
    });
    Removal::Working { target, result }
}

impl TandemApp {
    /// What the panel's button asks for: note the picture and the selection, then ask
    /// before anything is downloaded, or start.
    fn begin_removal(&mut self, ctx: &egui::Context) {
        let editor = &mut self.editor;
        let Some((layer, props, asset)) = editor.selected_images().into_iter().next() else {
            return;
        };
        let Some(region) = editor.area_of(layer).cloned() else {
            return;
        };
        editor.commit();
        let source = photo::source(&asset);
        let shown = raster_tools::render(&source, &props.edits, 1.0);
        let Some(redraw) =
            raster_tools::redraw_input(&shown, &source, &region, inpaint_model::SIDE)
        else {
            editor.say(tr("Select the object to remove, not the whole picture.").to_owned());
            return;
        };
        let target = Box::new(Target {
            layer,
            format: editor.active,
            asset,
            redraw,
        });
        let ready = model_store::path(&REMOVAL).is_some_and(|p| model_store::has(&REMOVAL, &p));
        self.removal = Some(if ready {
            work(target, ctx)
        } else {
            Removal::Ask(target)
        });
    }

    fn finish_removal(&mut self, target: &Target, drawn: &[[u8; 3]]) {
        let editor = &mut self.editor;
        // The design may have been changed from outside while the network worked.
        let unchanged = editor.doc.layer(target.layer).is_some_and(|layer| {
            let props = layer.props(target.format);
            props
                .asset
                .and_then(|id| editor.doc.asset(id))
                .is_some_and(|a| Arc::ptr_eq(a, &target.asset))
        });
        let step = target.redraw.step(drawn);
        match step {
            Some(step) if unchanged => {
                editor.active = target.format;
                editor.run_step([Command::AddEdit {
                    id: target.layer,
                    step: Box::new(Step::new(Op::Retouch(step))),
                }]);
            }
            _ => editor.say(tr("The picture changed, so nothing was removed.").to_owned()),
        }
    }

    pub(super) fn removal_dialog(&mut self, ctx: &egui::Context) {
        if std::mem::take(&mut self.editor.removal_asked) && self.removal.is_none() {
            self.begin_removal(ctx);
        }
        let Some(mut removal) = self.removal.take() else {
            return;
        };
        // What the threads have sent since the last frame.
        removal = match removal {
            Removal::Downloading {
                target,
                done,
                cancel,
                result,
            } => match result.try_recv() {
                Ok(Ok(())) => work(target, ctx),
                Ok(Err(failure)) => Removal::Failed(failure),
                Err(TryRecvError::Disconnected) => Removal::Failed(Failure::Network),
                Err(TryRecvError::Empty) => Removal::Downloading {
                    target,
                    done,
                    cancel,
                    result,
                },
            },
            Removal::Working { target, result } => match result.try_recv() {
                Ok(Ok(drawn)) => {
                    self.finish_removal(&target, &drawn);
                    return;
                }
                Ok(Err(failure)) => Removal::Failed(failure),
                Err(TryRecvError::Disconnected) => Removal::Failed(Failure::Wrong),
                Err(TryRecvError::Empty) => Removal::Working { target, result },
            },
            other => other,
        };
        let mut close = false;
        let mut allow = false;
        let enter = super::default_button::entered(ctx, "removal");
        let modal = dialog::modal("removal").show(ctx, |ui| {
            ui.set_width(340.0);
            dialog::title(ui, tr("Remove object (AI)"));
            match &removal {
                Removal::Ask(_) => {
                    let (size, host) = (megabytes(REMOVAL.bytes), inpaint_model::HOST);
                    ui.label(trf!(
                        "This needs a model of {size}, downloaded once from {host}. Your picture never leaves this computer.",
                        size,
                        host
                    ));
                    ui.label(
                        egui::RichText::new(tr("LaMa model, Apache 2.0 licence. Content-aware fill works without it."))
                            .small(),
                    );
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        allow = ui.add(dialog::primary(tr("Download"))).clicked();
                        close = ui.add(dialog::secondary(tr("Cancel"))).clicked();
                    });
                }
                Removal::Downloading { done, .. } => {
                    let done = done.load(Ordering::Relaxed);
                    let (got, size) = (megabytes(done), megabytes(REMOVAL.bytes));
                    ui.label(trf!("Downloading {got} of {size}", got, size));
                    ui.add(egui::ProgressBar::new(done as f32 / REMOVAL.bytes as f32));
                    ui.add_space(8.0);
                    close = dialog::alone(ui, dialog::secondary(tr("Cancel"))).clicked();
                    ctx.request_repaint_after(std::time::Duration::from_millis(200));
                }
                Removal::Working { .. } => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(tr("Removing the object. This takes a few seconds."));
                    });
                    ui.add_space(8.0);
                    close = dialog::alone(ui, dialog::secondary(tr("Cancel"))).clicked();
                }
                Removal::Failed(failure) => {
                    ui.label(tr(match failure {
                        Failure::Network => {
                            noop("The model could not be downloaded. Check the connection and try again.")
                        }
                        Failure::Wrong => {
                            noop("The model file is not the expected one. Delete it and download it again.")
                        }
                        Failure::Disk => noop("The model could not be saved or read on this computer."),
                        Failure::Cancelled => noop("The download was cancelled."),
                    }));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if matches!(failure, Failure::Wrong)
                            && ui.add(dialog::secondary(tr("Delete model"))).clicked()
                        {
                            delete_model();
                            close = true;
                        }
                        close |= ui.add(dialog::primary(tr("Close"))).clicked();
                    });
                }
            }
        });
        allow |= enter && matches!(removal, Removal::Ask(_));
        if close || modal.should_close() {
            // A download stops; a run that has started finishes unheard.
            if let Removal::Downloading { cancel, .. } = &removal {
                cancel.store(true, Ordering::Relaxed);
            }
            return;
        }
        self.removal = Some(match removal {
            Removal::Ask(target) if allow => download(target, ctx),
            other => other,
        });
    }
}

/// Whether the model has been downloaded.
pub fn has_model() -> bool {
    model_store::path(&REMOVAL).is_some_and(|p| model_store::has(&REMOVAL, &p))
}

/// Takes the downloaded model off this computer. It can be fetched again.
pub fn delete_model() {
    if let Some(path) = model_store::path(&REMOVAL) {
        let _ = std::fs::remove_file(path);
    }
}
