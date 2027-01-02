//! Help > How to use Kinwell: the common jobs step by step, and where things
//! are for someone coming from other design software.
//!
//! Buttons, panels and menu entries are named through [`Name`], so a step says
//! them as this app shows them, in every language.

use eframe::egui::{self, RichText, vec2};
use tandem_i18n::{fill, noop, tr};

use crate::theme;

/// Something a step points at.
#[derive(Clone, Copy)]
enum Name {
    /// A button, panel or box, by its English text.
    Label(&'static str),
    /// A menu, and an entry or submenu in it.
    Menu(&'static str, &'static str),
    /// A menu, a submenu in it and an entry in that.
    Submenu(&'static str, &'static str, &'static str),
    /// A shortcut, by the shipped one. A changed one is shown as changed.
    Key(&'static str),
    /// The button that copies one format's changes to the others.
    Apply(&'static str),
    /// A button that only shows a plus sign, beside the panel it names.
    Plus(&'static str),
}

impl Name {
    fn shown(self, ctx: &egui::Context) -> String {
        match self {
            Name::Label(text) => tr(text).to_string(),
            Name::Menu(menu, entry) => path(&[menu, entry]),
            Name::Submenu(menu, submenu, entry) => path(&[menu, submenu, entry]),
            Name::Key(shipped) => crate::keymap::shown(ctx, shipped),
            Name::Apply(format) => fill(
                tr("Apply {name} to all"),
                &[("name", tr(format).to_string())],
            ),
            Name::Plus(panel) => format!("{} (+)", tr(panel)),
        }
    }
}

/// Where an entry is, such as "File > Export again".
fn path(names: &[&'static str]) -> String {
    // The sign is not mirrored in right-to-left text, so it is chosen.
    let to = match tandem_i18n::current().is_right_to_left() {
        true => " ← ",
        false => " > ",
    };
    let shown: Vec<_> = (names.iter())
        .map(|name| tr(name).trim_end_matches(['…', '.']))
        .collect();
    shown.join(to)
}

struct Step {
    text: &'static str,
    /// What goes where the text says `{key}`.
    names: &'static [(&'static str, Name)],
}

impl Step {
    fn shown(&self, ctx: &egui::Context) -> String {
        let values: Vec<_> = (self.names.iter())
            .map(|(key, name)| (*key, name.shown(ctx)))
            .collect();
        fill(tr(self.text), &values)
    }
}

const fn step(text: &'static str, names: &'static [(&'static str, Name)]) -> Step {
    Step { text, names }
}

struct Topic {
    title: &'static str,
    steps: &'static [Step],
}

const ALL: Name = Name::Label(noop("All formats"));

const TOPICS: [Topic; 9] = [
    Topic {
        title: noop("Make a post in several formats"),
        steps: &[
            step(
                noop(
                    "{new} opens the first screen. Pick the formats there and press the orange button.",
                ),
                &[("new", Name::Menu(noop("File"), noop("New")))],
            ),
            step(
                noop(
                    "To add a format later, press + beside {formats}, at the top of the list on the left.",
                ),
                &[("formats", Name::Label(noop("Formats")))],
            ),
            step(
                noop(
                    "With {all} on, draw with {rectangle} or {ellipse}, write with {text}, or drop a picture on a format. The layer shows in every format.",
                ),
                &[
                    ("all", ALL),
                    ("rectangle", Name::Key("R")),
                    ("ellipse", Name::Key("O")),
                    ("text", Name::Key("T")),
                ],
            ),
            step(
                noop(
                    "To arrange one of the other formats differently, click its name above the canvas with nothing selected, then pick an arrangement under {layout} on the right.",
                ),
                &[("layout", Name::Label(noop("Layout")))],
            ),
        ],
    },
    Topic {
        title: noop("Change just one format"),
        steps: &[
            step(
                noop(
                    "Click a format's name in the bar above the canvas, or press {key}. Changes then stay in that format.",
                ),
                &[("key", Name::Key("Q"))],
            ),
            step(
                noop("An orange mark shows what differs from the other formats."),
                &[],
            ),
            step(
                noop(
                    "With a changed layer selected, {link} on the right gives it the shared version back, and {apply} copies this one to the others.",
                ),
                &[
                    ("link", Name::Label(noop("Link"))),
                    ("apply", Name::Apply(noop("Story"))),
                ],
            ),
            step(
                noop("Click {all} or press {key} again to go back."),
                &[("all", ALL), ("key", Name::Key("Q"))],
            ),
        ],
    },
    Topic {
        title: noop("Make a carousel"),
        steps: &[
            step(
                noop("Click a feed, story or square format, then choose {add}."),
                &[(
                    "add",
                    Name::Submenu(noop("Object"), noop("Carousel"), noop("Add slide")),
                )],
            ),
            step(
                noop(
                    "The buttons under the format add, copy, move and delete slides. A picture or shape can run across two of them.",
                ),
                &[],
            ),
            step(noop("Export saves each slide as its own picture."), &[]),
        ],
    },
    Topic {
        title: noop("Work with pictures"),
        steps: &[
            step(
                noop("Drop a picture on a format, or choose {place}."),
                &[(
                    "place",
                    Name::Menu(noop("File"), noop("Place image or design…")),
                )],
            ),
            step(
                noop(
                    "To crop, select it, press {key} and drag a handle inward, or draw a box over the part to keep. {reset} shows it all again.",
                ),
                &[
                    ("key", Name::Key("C")),
                    ("reset", Name::Menu(noop("Image"), noop("Reset crop"))),
                ],
            ),
            step(
                noop("{background} cuts out the subject."),
                &[(
                    "background",
                    Name::Menu(noop("Image"), noop("Remove background")),
                )],
            ),
            step(
                noop(
                    "If a placed file is saved again in another program, Kinwell offers to update it in every format.",
                ),
                &[],
            ),
        ],
    },
    Topic {
        title: noop("Bring files from other programs"),
        steps: &[
            step(
                noop(
                    "{open} reads PowerPoint, Photoshop (PSD), Illustrator (AI), PDF, SVG and picture files.",
                ),
                &[("open", Name::Menu(noop("File"), noop("Open…")))],
            ),
            step(
                noop("Photoshop: open the PSD. Its layers keep their names."),
                &[],
            ),
            step(
                noop(
                    "Illustrator: save the .ai file with “Create PDF Compatible File” on. Text stays editable and each artboard becomes a format.",
                ),
                &[],
            ),
            step(
                noop(
                    "Canva: download as PowerPoint, SVG or PDF. Figma: export as SVG or PDF. Then open that file.",
                ),
                &[],
            ),
            step(
                noop(
                    "Open a feed and a story of the same card together and they become one design with two formats.",
                ),
                &[],
            ),
        ],
    },
    Topic {
        title: noop("Make many versions from a spreadsheet"),
        steps: &[
            step(
                noop(
                    "Save the table as an Excel (.xlsx) or CSV file. Its first line names the columns.",
                ),
                &[],
            ),
            step(
                noop(
                    "In a text, write {{column}}, or give a layer the column's name. A text takes the words, a picture the file named in the cell, a shape a colour such as #1A7F4B.",
                ),
                &[],
            ),
            step(
                noop("Choose {sheet}, pick the file and look through the rows in the preview."),
                &[(
                    "sheet",
                    Name::Submenu(
                        noop("File"),
                        noop("More ways to export"),
                        noop("Export from spreadsheet…"),
                    ),
                )],
            ),
            step(
                noop(
                    "Choose a folder and press {export}. Each row makes its own files, one for each format.",
                ),
                &[("export", Name::Label(noop("Export")))],
            ),
        ],
    },
    Topic {
        title: noop("Export"),
        steps: &[
            step(
                noop("With {all} on, press {button} at the top right, or {key}."),
                &[
                    ("all", ALL),
                    ("button", Name::Label(noop("Export all"))),
                    ("key", Name::Key("Ctrl+Shift+E")),
                ],
            ),
            step(
                noop(
                    "Tick the formats and the file types: PNG, JPG, WebP, TIFF, GIF, AVIF, PDF, SVG, PSD or PowerPoint.",
                ),
                &[],
            ),
            step(
                noop(
                    "The list on the right shows every file with its size, and what will not be kept.",
                ),
                &[],
            ),
            step(
                noop(
                    "Press the button at the bottom and choose a folder. {again} repeats the last export.",
                ),
                &[("again", Name::Menu(noop("File"), noop("Export again")))],
            ),
        ],
    },
    Topic {
        title: noop("Edit with AI"),
        steps: &[
            step(
                noop("Press {ask} at the top right."),
                &[("ask", Name::Label(noop("Ask AI")))],
            ),
            step(
                noop(
                    "To use an assistant such as Claude Desktop, which needs no key, press {setup} or open {connect}, tick {allow} and follow the numbered steps.",
                ),
                &[
                    ("setup", Name::Label(noop("Set up an assistant"))),
                    ("connect", Name::Label(noop("Connect an assistant (MCP)"))),
                    ("allow", Name::Label(noop("Allow AI connections"))),
                ],
            ),
            step(
                noop(
                    "Or paste an Anthropic API key to type requests in Kinwell. Its use is billed to that account.",
                ),
                &[],
            ),
            step(
                noop("Write what you want changed. {key} takes a change back."),
                &[("key", Name::Key("Ctrl+Z"))],
            ),
        ],
    },
    Topic {
        title: noop("Privacy and internet"),
        steps: &[
            step(
                noop(
                    "Your designs stay on this computer. Kinwell needs no account and collects nothing about how you use it.",
                ),
                &[],
            ),
            step(
                noop(
                    "When it starts, Kinwell asks GitHub whether a newer version is out. Nothing about your work is sent. To turn this off, use {check}.",
                ),
                &[(
                    "check",
                    Name::Menu(
                        noop("Help"),
                        noop("Check for new versions when the app starts"),
                    ),
                )],
            ),
            step(
                noop(
                    "With an API key, {ask} sends your requests, the design and its pictures to Anthropic. A connected assistant passes what it reads on to the company that runs it.",
                ),
                &[("ask", Name::Label(noop("Ask AI")))],
            ),
            step(
                noop(
                    "{remove} asks before downloading its model from huggingface.co, once. Your picture is not sent.",
                ),
                &[(
                    "remove",
                    Name::Menu(noop("Image"), noop("Remove object (AI)")),
                )],
            ),
            step(
                noop(
                    "A design file, and a package for another designer, keep your original photo files, which can say where they were taken.",
                ),
                &[],
            ),
        ],
    },
];

const TABLE: &str = noop("Where it is in Kinwell");

/// What other programs call a thing, and where it is here.
const PLACES: &[(&str, &[Name])] = &[
    (
        noop("Artboards, frames, pages or resizing"),
        &[Name::Plus(noop("Formats"))],
    ),
    (
        noop("Properties or options bar"),
        &[Name::Label(noop(
            "The panel on the right and the bar above the canvas",
        ))],
    ),
    (
        noop("Components or symbols"),
        &[Name::Menu(noop("Object"), noop("Make symbol"))],
    ),
    (
        noop("Brand kit or libraries"),
        &[
            Name::Menu(noop("Object"), noop("Save to library")),
            Name::Submenu(noop("File"), noop("Brand"), noop("Save brand…")),
        ],
    ),
    (
        noop("Layer styles or effects"),
        &[Name::Menu(noop("Object"), noop("Layer style"))],
    ),
    (
        noop("Adjustment layers"),
        &[Name::Menu(noop("Image"), noop("New adjustment layer"))],
    ),
    (
        noop("Pathfinder or boolean shapes"),
        &[Name::Menu(noop("Object"), noop("Pathfinder"))],
    ),
    (
        noop("Turning text into shapes"),
        &[Name::Menu(noop("Type"), noop("Create outlines"))],
    ),
    (
        noop("Clipping masks"),
        &[Name::Menu(noop("Object"), noop("Clipping mask"))],
    ),
    (
        noop("Removing a background"),
        &[Name::Menu(noop("Image"), noop("Remove background"))],
    ),
    (
        noop("Carousel or multi-page post"),
        &[Name::Submenu(
            noop("Object"),
            noop("Carousel"),
            noop("Add slide"),
        )],
    ),
    (
        noop("Charts, tables and QR codes"),
        &[
            Name::Submenu(noop("Object"), noop("Insert"), noop("Chart…")),
            Name::Submenu(noop("Object"), noop("Insert"), noop("Table…")),
            Name::Submenu(noop("Object"), noop("Insert"), noop("QR code…")),
        ],
    ),
    (noop("Crop"), &[Name::Key("C")]),
    (
        noop("Opacity of a whole group"),
        &[Name::Key("Ctrl+G"), Name::Label(noop("Appearance"))],
    ),
    (noop("Comments"), &[Name::Key("Shift+C")]),
    (
        noop("Version history"),
        &[Name::Menu(noop("File"), noop("Versions…"))],
    ),
    (
        noop("Preview as it will be posted"),
        &[Name::Menu(noop("View"), noop("Preview in feed and story…"))],
    ),
    (
        noop("Export or download"),
        &[Name::Menu(noop("File"), noop("Export all formats…"))],
    ),
    (
        noop("Bulk create, data merge or variables"),
        &[Name::Submenu(
            noop("File"),
            noop("More ways to export"),
            noop("Export from spreadsheet…"),
        )],
    ),
    (
        noop("Quick actions or command search"),
        &[
            Name::Menu(noop("Help"), noop("Search commands…")),
            Name::Key("Ctrl+K"),
        ],
    ),
    (
        noop("Moving without a mouse"),
        &[Name::Key("F6"), Name::Key(noop("Tab"))],
    ),
    (
        noop("Your own shortcuts"),
        &[Name::Menu(noop("Edit"), noop("Change shortcuts…"))],
    ),
];

/// The open guide: which topic is shown. The table comes after the last one.
#[derive(Default)]
pub struct Help {
    at: usize,
}

impl Help {
    /// Draws the window. It stays beside the work, which goes on under it.
    /// Answers whether it is still open.
    pub fn show(&mut self, ctx: &egui::Context) -> bool {
        let mut open = true;
        egui::Window::new(tr("How to use Kinwell"))
            .id(egui::Id::unique("how-to"))
            .open(&mut open)
            .collapsible(true)
            .resizable(false)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .show(ctx, |ui| {
                crate::mirror::inside(ui, |ui| self.contents(ui));
            });
        open
    }

    /// The topics beside what the chosen one says.
    fn contents(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_top(|ui| {
            crate::mirror::vertical(ui, |ui| {
                ui.set_width(210.0);
                let titles = TOPICS.iter().map(|t| t.title).chain([TABLE]);
                for (at, title) in titles.enumerate() {
                    if ui.selectable_label(self.at == at, tr(title)).clicked() {
                        self.at = at;
                    }
                }
            });
            ui.separator();
            crate::mirror::vertical(ui, |ui| {
                ui.set_width(440.0);
                egui::ScrollArea::vertical()
                    .id_salt(("how-to", self.at))
                    .max_height(440.0)
                    .min_scrolled_height(440.0)
                    .show(ui, |ui| match TOPICS.get(self.at) {
                        Some(topic) => steps(ui, topic),
                        None => places(ui),
                    });
            });
        });
    }
}

fn heading(ui: &mut egui::Ui, title: &'static str) {
    let title = RichText::new(tr(title)).font(theme::semibold(15.0));
    ui.label(title.color(theme::TEXT));
    ui.add_space(8.0);
}

fn steps(ui: &mut egui::Ui, topic: &Topic) {
    heading(ui, topic.title);
    for (at, step) in topic.steps.iter().enumerate() {
        ui.horizontal_top(|ui| {
            ui.label(RichText::new(format!("{}.", at + 1)).color(theme::DIM));
            let text = step.shown(ui.ctx());
            ui.add(egui::Label::new(RichText::new(text).color(theme::SOFT)).wrap());
        });
        ui.add_space(6.0);
    }
}

fn places(ui: &mut egui::Ui) {
    heading(ui, TABLE);
    let grid = |ui: &mut egui::Ui| {
        egui::Grid::new("how-to-places")
            .num_columns(2)
            .spacing(vec2(16.0, 8.0))
            .striped(true)
            .show(ui, |ui| {
                let row = |ui: &mut egui::Ui, first: RichText, second: RichText| {
                    let cell = |ui: &mut egui::Ui, text: RichText| {
                        crate::mirror::cell(ui, 200.0, |ui| {
                            ui.add(egui::Label::new(text).wrap());
                        });
                    };
                    crate::mirror::two(ui, |ui| cell(ui, first), |ui| cell(ui, second));
                    ui.end_row();
                };
                let title = |text| RichText::new(tr(text)).color(theme::DIM);
                row(
                    ui,
                    title(noop("In other programs")),
                    title(noop("In Kinwell")),
                );
                for (term, names) in PLACES {
                    let here: Vec<_> = names.iter().map(|n| n.shown(ui.ctx())).collect();
                    let term = RichText::new(tr(term)).color(theme::SOFT);
                    row(ui, term, RichText::new(here.join("\n")).color(theme::TEXT));
                }
            });
    };
    crate::mirror::table(ui, grid);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::Canvas;
    use crate::editor::Editor;
    use crate::panels::menu::commands;
    use tandem_core::{Document, TextEngine};

    fn names() -> impl Iterator<Item = Name> {
        let steps = TOPICS.iter().flat_map(|t| t.steps);
        let in_steps = steps.flat_map(|s| s.names.iter().map(|(_, name)| *name));
        in_steps.chain(PLACES.iter().flat_map(|(_, names)| names.iter().copied()))
    }

    /// A renamed or moved entry must not leave the guide pointing nowhere.
    #[test]
    fn every_menu_the_guide_names_is_there() {
        let editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
        let canvas = Canvas::default();
        let mut listed = Vec::new();
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            listed = commands(ui, &editor, &canvas, &[], &[]);
        });
        output.textures_delta.clear();
        for name in names() {
            let there = match name {
                Name::Menu(menu, entry) => {
                    let submenu = format!("{menu} › {entry}");
                    listed
                        .iter()
                        .any(|c| (c.menu == menu && c.name == entry) || c.menu == submenu)
                }
                Name::Submenu(menu, submenu, entry) => {
                    let place = format!("{menu} › {submenu}");
                    listed.iter().any(|c| c.menu == place && c.name == entry)
                }
                _ => continue,
            };
            assert!(there, "no {}", name.shown(&ctx));
        }
    }

    #[test]
    fn every_step_names_what_it_asks_for() {
        for step in TOPICS.iter().flat_map(|t| t.steps) {
            for (key, _) in step.names {
                assert!(step.text.contains(&format!("{{{key}}}")), "{}", step.text);
            }
            let left = step.shown(&egui::Context::default());
            let left = left.replace("{{column}}", "");
            assert!(!left.contains('{'), "{left}");
        }
    }
}
