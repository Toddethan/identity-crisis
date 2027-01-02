//! The privacy policy and terms of service, and asking people to accept both
//! before the game does anything else. The words are in `PRIVACY.md` and
//! `TERMS.md`.

use crate::app::{primary, ACCENT, BG, MUTED, TEXT};
use crate::art::{art, heavy, semibold};
use crate::table::{animate, drifting_cards, plate_frame, room};
use eframe::egui::{self, vec2, Align, Align2, Button, Frame, Layout, RichText, ScrollArea, Ui};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Something people have to accept.
pub struct Document {
    title: &'static str,
    /// The whole thing.
    text: &'static str,
    /// Said up front. The rest is a click away.
    opening: &'static str,
    summary: [&'static str; 4],
    note: &'static str,
    /// Where accepting it is remembered.
    file: &'static str,
    /// Raise this when it changes in a way that matters, and everyone is asked
    /// to accept it again.
    version: u32,
}

pub const PRIVACY: Document = Document {
    title: "Privacy policy",
    text: include_str!("../PRIVACY.md"),
    opening: "Here's how Identity Crisis handles your information:",
    summary: [
        "No accounts, ads or tracking. The game sends nothing about you to its maker.",
        "Your settings and friends list are kept on your own computer.",
        "People you play with see your name and what you do in the game. Some can also see your IP address.",
        "Online play uses servers run by another company, n0. They can see your IP address, but not what you send.",
    ],
    note: "Nothing goes online until you accept. If you're under 13, ask a parent or guardian to accept for you.",
    file: "privacy.txt",
    version: 1,
};

pub const TERMS: Document = Document {
    title: "Terms of service",
    text: include_str!("../TERMS.md"),
    opening: "These are the rules for using Identity Crisis:",
    summary: [
        "The game is free to play with your friends. Don't sell it or pass it off as your own.",
        "Treat other players decently, and don't cheat or attack the game.",
        "You're responsible for the names and pictures you bring into it.",
        "The game comes as it is, with no promises that it will always work.",
    ],
    note: "If you're under 13, ask a parent or guardian to accept for you.",
    file: "terms.txt",
    version: 1,
};

const ALL: [&Document; 2] = [&PRIVACY, &TERMS];

fn folder() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA").map(PathBuf::from);
    let base = base.or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")))?;
    Some(base.join("identity-crisis"))
}

impl Document {
    /// Whether this version, or a later one, has been accepted on this computer.
    fn accepted_in(&self, folder: &Path) -> bool {
        let text = std::fs::read_to_string(folder.join(self.file)).ok();
        text.and_then(|text| text.trim().parse::<u32>().ok()).is_some_and(|v| v >= self.version)
    }

    /// If this can't be saved, they're asked again next time.
    fn accept_in(&self, folder: &Path) {
        let _ = std::fs::create_dir_all(folder);
        let _ = std::fs::write(folder.join(self.file), self.version.to_string());
    }
}

/// The screen people see until they've accepted everything.
pub struct Ask {
    /// Still to accept, first one first.
    left: Vec<&'static Document>,
    steps: usize,
    reading: bool,
    /// When this step came up.
    since: Instant,
}

impl Ask {
    pub fn new() -> Self {
        let folder = folder();
        let left: Vec<_> = ALL.into_iter().filter(|d| !folder.as_ref().is_some_and(|f| d.accepted_in(f))).collect();
        Self { steps: left.len(), left, reading: false, since: Instant::now() }
    }

    /// Called while something else is on screen, so a click meant for that
    /// isn't taken as accepting.
    pub fn wait(&mut self) {
        self.since = Instant::now();
    }

    pub fn done(&self) -> bool {
        self.left.is_empty()
    }

    /// True once they've accepted everything.
    pub fn show(&mut self, ui: &mut Ui) -> bool {
        let Some(document) = self.left.first().copied() else { return true };
        let step = self.steps - self.left.len() + 1;
        let ctx = ui.ctx().clone();
        let mut yes = false;
        egui::CentralPanel::default().frame(Frame::new().fill(BG)).show(ui, |ui| {
            let whole = ui.max_rect();
            room(ui.painter(), whole);
            drifting_cards(ui.painter(), whole, ui.input(|i| i.time));
            animate(&ctx);
        });
        egui::Area::new(egui::Id::unique(document.file)).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(&ctx, |ui| {
            plate_frame().fill(BG).inner_margin(26).show(ui, |ui| {
                ui.set_width(620.0);
                ui.spacing_mut().item_spacing.y = 9.0;
                ui.horizontal(|ui| {
                    ui.add(egui::Image::new(&art().logo).fit_to_exact_size(vec2(54.0, 54.0)));
                    ui.label(RichText::new(document.title).font(heavy(30.0)).color(ACCENT));
                    if self.steps > 1 {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(RichText::new(format!("Step {step} of {}", self.steps)).font(semibold(15.0)).color(MUTED));
                        });
                    }
                });
                if self.reading {
                    // Starts at the top for each one.
                    ui.push_id(document.file, |ui| words(ui, document, (ctx.content_rect().height() - 290.0).clamp(220.0, 460.0)));
                } else {
                    ui.label(RichText::new(document.opening).size(17.0));
                    for line in document.summary {
                        bullet(ui, line, 16.0);
                    }
                }
                ui.add_space(2.0);
                let other = if self.reading { "Back to the short version".to_string() } else { format!("Read the full {}", document.title.to_lowercase()) };
                if ui.add(Button::new(RichText::new(other).size(15.0)).min_size(vec2(0.0, 32.0))).clicked() {
                    self.reading = !self.reading;
                }
                ui.label(RichText::new(document.note).color(MUTED));
                ui.add_space(4.0);
                ui.allocate_ui_with_layout(vec2(ui.available_width(), 48.0), Layout::right_to_left(Align::Center), |ui| {
                    let last = self.left.len() == 1;
                    yes = ui.add(primary(if last { "Accept and play" } else { "Accept" }).min_size(vec2(190.0, 48.0)).font(19.0)).clicked();
                    if ui.add(Button::new(RichText::new("Quit").size(16.0)).min_size(vec2(90.0, 42.0))).clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
            });
        });
        // A double click on one step shouldn't accept the next one too.
        if yes && self.since.elapsed() > Duration::from_millis(700) {
            if let Some(folder) = folder() {
                document.accept_in(&folder);
            }
            self.left.remove(0);
            self.reading = false;
            self.since = Instant::now();
        }
        self.done()
    }
}

/// For reading it again from Settings. True when they're done.
pub fn reader(ctx: &egui::Context, document: &Document) -> bool {
    let modal = egui::Modal::new(egui::Id::unique("policy")).frame(plate_frame().fill(BG).inner_margin(26)).show(ctx, |ui| {
        ui.set_width(620.0);
        words(ui, document, (ctx.content_rect().height() - 190.0).clamp(220.0, 560.0));
        ui.add_space(10.0);
        ui.add(primary("Close").min_size(vec2(110.0, 38.0))).clicked()
    });
    modal.inner || modal.should_close()
}

fn bullet(ui: &mut Ui, text: &str, size: f32) {
    ui.horizontal_top(|ui| {
        let (dot, _) = ui.allocate_exact_size(vec2(14.0, size * 1.3), egui::Sense::hover());
        ui.painter().circle_filled(dot.center(), 3.5, ACCENT);
        ui.add(egui::Label::new(RichText::new(text).size(size)).wrap());
    });
}

fn words(ui: &mut Ui, document: &Document, height: f32) {
    ScrollArea::vertical().id_salt("policy").max_height(height).min_scrolled_height(height).auto_shrink([false, true]).show(ui, |ui| {
        ui.set_width(ui.available_width() - 12.0);
        ui.spacing_mut().item_spacing.y = 7.0;
        for line in lines(document.text) {
            match line {
                Line::Title(text) => drop(ui.label(RichText::new(text).font(heavy(24.0)).color(TEXT))),
                Line::Heading(text) => {
                    ui.add_space(6.0);
                    ui.label(RichText::new(text).font(semibold(18.0)).color(ACCENT));
                }
                Line::Point(text) => bullet(ui, &text, 15.0),
                Line::Words(text) => drop(ui.add(egui::Label::new(RichText::new(text).size(15.0)).wrap())),
            }
        }
    });
}

enum Line {
    Title(String),
    Heading(String),
    Point(String),
    Words(String),
}

/// Reads the few kinds of Markdown that the documents use, with each paragraph
/// on one line.
fn lines(text: &str) -> impl Iterator<Item = Line> + '_ {
    text.lines().map(str::trim).filter(|l| !l.is_empty()).map(|line| {
        let plain = |text: &str| text.replace('`', "");
        match line.split_once(' ') {
            Some(("#", text)) => Line::Title(plain(text)),
            Some(("##", text)) => Line::Heading(plain(text)),
            Some(("-", text)) => Line::Point(plain(text)),
            _ => Line::Words(plain(line)),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepting_is_remembered_until_the_words_change() {
        let folder = std::env::temp_dir().join(format!("identity-crisis-privacy-{}", std::process::id()));
        for document in ALL {
            assert!(!document.accepted_in(&folder));
            document.accept_in(&folder);
            assert!(document.accepted_in(&folder));
            std::fs::write(folder.join(document.file), (document.version - 1).to_string()).unwrap();
            assert!(!document.accepted_in(&folder), "an older one");
            std::fs::write(folder.join(document.file), "yes").unwrap();
            assert!(!document.accepted_in(&folder));
        }
        // Each is remembered by itself.
        PRIVACY.accept_in(&folder);
        assert!(PRIVACY.accepted_in(&folder) && !TERMS.accepted_in(&folder));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_documents_read_as_plain_words() {
        for document in ALL {
            let mut headings = 0;
            for line in lines(document.text) {
                let (Line::Title(text) | Line::Heading(text) | Line::Point(text) | Line::Words(text)) = &line;
                headings += usize::from(matches!(line, Line::Heading(_)));
                assert!(!text.contains(['#', '*', '`', '[', ']']), "{text}");
            }
            assert!(headings >= 8, "{}", document.title);
        }
    }
}
