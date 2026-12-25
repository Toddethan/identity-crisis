//! Where the host adds pictures: drag a file onto a character, or select a
//! character and paste an image.

use crate::app::{paint_portrait, primary, BG, CORAL, GREEN, HOVER, MUTED, PANEL, RAISED, TEXT, ACCENT};
use eframe::egui::{self, vec2, Button, Color32, CornerRadius, FontId, Rect, RichText, ScrollArea, Sense, TextEdit, Ui};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use identity_crisis::characters::{simplify, Database};
use identity_crisis::pictures;

type Loaded = (usize, u32, Option<image::RgbaImage>);

pub struct PicturesScreen {
    names: Vec<String>,
    /// Section titles, each with its characters.
    sections: Vec<(String, Vec<usize>)>,
    files: HashMap<usize, PathBuf>,
    textures: HashMap<usize, egui::TextureHandle>,
    requested: HashSet<usize>,
    /// Bumped when a picture changes, so an older load can't replace it.
    edition: HashMap<usize, u32>,
    jobs: Sender<(usize, u32, PathBuf)>,
    loaded: Receiver<Loaded>,
    selected: Option<usize>,
    filter: String,
    missing_only: bool,
    message: Option<(String, Color32)>,
}

impl PicturesScreen {
    pub fn open(ctx: &egui::Context) -> Result<Self, String> {
        let db = Database::load_all()?;
        let names = db.names();
        // The first groups say where characters are from and don't overlap, so
        // they make good sections. Stop when they start to repeat people.
        let mut sections: Vec<(String, Vec<usize>)> = Vec::new();
        let mut placed = HashSet::new();
        for group in &db.groups {
            let members = db.members(&group.tag);
            if members.iter().any(|m| placed.contains(m)) {
                break;
            }
            placed.extend(members.iter().copied());
            sections.push((group.name.clone(), members));
        }
        for (title, everyone) in [("Everyone else", db.everyone(false)), ("History and legends", db.everyone(true))] {
            let rest: Vec<usize> = everyone.into_iter().filter(|i| placed.insert(*i)).collect();
            if !rest.is_empty() {
                sections.push((title.into(), rest));
            }
        }
        let (jobs, todo) = mpsc::channel::<(usize, u32, PathBuf)>();
        let (done, loaded) = mpsc::channel();
        let waker = ctx.clone();
        std::thread::spawn(move || {
            for (character, edition, path) in todo {
                if done.send((character, edition, pictures::thumbnail(&path))).is_err() {
                    return;
                }
                waker.request_repaint();
            }
        });
        Ok(Self {
            files: pictures::find(&names),
            names,
            sections,
            textures: HashMap::new(),
            requested: HashSet::new(),
            edition: HashMap::new(),
            jobs,
            loaded,
            selected: None,
            filter: String::new(),
            missing_only: false,
            message: None,
        })
    }

    /// Draws the screen. Returns true when the host is finished.
    pub fn show(&mut self, ui: &mut Ui) -> bool {
        let ctx = ui.ctx().clone();
        while let Ok((character, edition, picture)) = self.loaded.try_recv() {
            if self.edition.get(&character).copied().unwrap_or(0) != edition {
                continue;
            }
            if let Some(p) = picture {
                let size = [p.width() as usize, p.height() as usize];
                let image = egui::ColorImage::from_rgba_unmultiplied(size, &p);
                self.textures.insert(character, ctx.load_texture(format!("thumb {character}"), image, Default::default()));
            }
        }

        let mut done = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Pictures").font(crate::art::heavy(28.0)).color(ACCENT));
            ui.label(RichText::new(format!("{} of {} done", self.files.len(), self.names.len())).size(17.0).color(MUTED));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                done = ui.add(primary("Done")).clicked();
                if ui.button("Open folder").clicked() {
                    self.open_folder();
                }
            });
        });
        ui.label("Drag a picture file onto a character. Or click a character, then press Ctrl+V to paste an image you copied from the web.");
        ui.label(RichText::new("Dropping several files at once matches them to characters by file name.").color(MUTED));
        ui.horizontal(|ui| {
            ui.add(TextEdit::singleline(&mut self.filter).hint_text("Find a character").desired_width(220.0).margin(8));
            ui.checkbox(&mut self.missing_only, "Only show missing");
            if let Some((text, color)) = &self.message {
                ui.label(RichText::new(text).color(*color));
            }
        });
        ui.add_space(6.0);

        let dragging = ctx.input(|i| !i.raw.hovered_files.is_empty());
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        let pasted = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::PasteImage(image) => Some(image.clone()),
                _ => None,
            })
        });
        if dragging {
            // Mouse moves aren't reported during a drag, so keep looking.
            ctx.request_repaint();
        }
        let pointer = if dragging || !dropped.is_empty() { drag_position(&ctx) } else { None };

        let mut under_pointer = None;
        let filter = simplify(&self.filter);
        let sections = std::mem::take(&mut self.sections);
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let clip = ui.clip_rect();
            for (title, members) in &sections {
                let shown: Vec<usize> = members
                    .iter()
                    .copied()
                    .filter(|i| !self.missing_only || !self.files.contains_key(i) || self.selected == Some(*i))
                    .filter(|i| simplify(&self.names[*i]).contains(&filter))
                    .collect();
                if shown.is_empty() {
                    continue;
                }
                let have = members.iter().filter(|i| self.files.contains_key(i)).count();
                ui.label(RichText::new(format!("{title}  {have}/{}", members.len())).size(18.0));
                let across = (((ui.available_width() - 14.0) / 128.0).floor() as usize).max(1);
                let width = (ui.available_width() - 14.0) / across as f32 - 8.0;
                for row in shown.chunks(across) {
                    ui.horizontal(|ui| {
                        for &i in row {
                            let rect = self.tile(ui, i, width, pointer.filter(|p| clip.contains(*p)));
                            if pointer.is_some_and(|p| rect.contains(p) && clip.contains(p)) {
                                under_pointer = Some(i);
                            }
                        }
                    });
                }
                ui.add_space(12.0);
            }
        });
        self.sections = sections;

        match dropped.as_slice() {
            [] => {}
            [one] => match under_pointer.or_else(|| pictures::match_file(&self.names, one)) {
                Some(character) => {
                    let result = pictures::add_file(&self.names[character], one);
                    self.report(character, result);
                }
                None => self.message = Some(("Drop the picture on top of a character.".into(), CORAL)),
            },
            many => self.add_many(many),
        }
        if let Some(image) = pasted {
            match self.selected {
                Some(character) => {
                    let pixels = image.pixels().iter().flat_map(|p| p.to_srgba_unmultiplied()).collect();
                    let result = pictures::add_pixels(&self.names[character], image.resolution()[0], image.resolution()[1], pixels);
                    self.report(character, result);
                }
                None => self.message = Some(("Click a character first, then paste.".into(), CORAL)),
            }
        }
        done
    }

    fn tile(&mut self, ui: &mut Ui, index: usize, width: f32, pointer: Option<egui::Pos2>) -> Rect {
        let (rect, tile) = ui.allocate_exact_size(vec2(width, width + 24.0), Sense::click());
        if !ui.is_rect_visible(rect) {
            return rect;
        }
        let name = &self.names[index];
        let has_picture = self.files.contains_key(&index);
        if has_picture && self.requested.insert(index) {
            let edition = self.edition.get(&index).copied().unwrap_or(0);
            let _ = self.jobs.send((index, edition, self.files[&index].clone()));
        }
        let selected = self.selected == Some(index);
        let target = pointer.is_some_and(|p| rect.contains(p));
        let fill = if target { GREEN } else if selected { ACCENT } else if tile.hovered() { HOVER } else { RAISED };
        ui.painter().rect_filled(rect, CornerRadius::same(8), fill);
        let photo = Rect::from_min_size(rect.min + vec2(4.0, 4.0), vec2(width - 8.0, width - 8.0));
        paint_portrait(ui, self.textures.get(&index), index, name, photo, if has_picture { 1.0 } else { 0.35 });
        let color = if selected || target { BG } else { TEXT };
        let mut job = egui::text::LayoutJob::simple_singleline(name.clone(), FontId::proportional(13.0), color);
        job.wrap = egui::text::TextWrapping::truncate_at_width(width - 8.0);
        let galley = ui.painter().layout_job(job);
        ui.painter().galley(egui::pos2(rect.center().x - galley.size().x / 2.0, rect.bottom() - 21.0), galley, color);
        let tile = tile.on_hover_text(name.as_str());
        if has_picture {
            let corner = Rect::from_min_size(rect.right_top() + vec2(-28.0, 6.0), vec2(22.0, 22.0));
            let remove = ui.put(corner, Button::new(RichText::new("X").size(12.0)).fill(PANEL)).on_hover_text("Remove this picture");
            if remove.clicked() {
                let result = pictures::remove(&self.names[index]).map_err(|e| e.to_string());
                self.changed(index);
                self.message = Some(match result {
                    Ok(()) => (format!("Removed. The file is still in pictures\\_removed."), MUTED),
                    Err(e) => (e, CORAL),
                });
                return rect;
            }
        }
        if tile.clicked() {
            self.selected = if selected { None } else { Some(index) };
        }
        rect
    }

    fn report(&mut self, character: usize, result: Result<(), String>) {
        self.message = Some(match result {
            Ok(()) => (format!("Saved a picture for {}.", self.names[character]), GREEN),
            Err(e) => (e, CORAL),
        });
        self.changed(character);
    }

    fn add_many(&mut self, files: &[PathBuf]) {
        let (mut saved, mut missed) = (0, Vec::new());
        for file in files {
            let character = pictures::match_file(&self.names, file);
            if character.is_some_and(|c| pictures::add_file(&self.names[c], file).is_ok()) {
                saved += 1;
                self.changed(character.unwrap());
            } else {
                missed.push(file.file_name().unwrap_or_default().to_string_lossy().into_owned());
            }
        }
        self.message = Some(if missed.is_empty() {
            (format!("Saved {saved} pictures."), GREEN)
        } else {
            let list = missed.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
            let more = if missed.len() > 3 { format!(" and {} more", missed.len() - 3) } else { String::new() };
            (format!("Saved {saved}. No match for {list}{more}. Drop those one at a time."), CORAL)
        });
    }

    fn changed(&mut self, character: usize) {
        self.files = pictures::find(&self.names);
        self.textures.remove(&character);
        self.requested.remove(&character);
        *self.edition.entry(character).or_default() += 1;
    }

    fn open_folder(&mut self) {
        let program = if cfg!(windows) { "explorer" } else { "xdg-open" };
        let opened = pictures::prepare_folder(&self.names).and_then(|f| std::process::Command::new(program).arg(f).spawn());
        if let Err(e) = opened {
            self.message = Some((format!("Could not open the pictures folder: {e}"), CORAL));
        }
    }
}

/// Where a dragged file is, in window coordinates.
fn drag_position(ctx: &egui::Context) -> Option<egui::Pos2> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};
        let mut at = POINT { x: 0, y: 0 };
        // SAFETY: `at` is a valid place for the answer.
        if unsafe { GetCursorPos(&mut at) } == 0 {
            return None;
        }
        let window = ctx.input(|i| i.viewport().inner_rect)?;
        let scale = ctx.pixels_per_point();
        Some(egui::pos2(at.x as f32 / scale, at.y as f32 / scale) - window.min.to_vec2())
    }
    #[cfg(not(windows))]
    ctx.input(|i| i.pointer.latest_pos())
}
