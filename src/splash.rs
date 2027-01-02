//! The studio logo when the game opens. It pops up, a beaver we never see takes
//! bites out of it, and the whole thing bursts into wood chips that fall past
//! the menu. A click or a key skips it.
//!
//! The chips aren't swapped in for the logo. They are the logo: it's cut into
//! pieces that fit together, with its picture on the front and wood behind.

use crate::sound::{self, Effect};
use eframe::egui::{self, epaint::Vertex, pos2, vec2, Color32, CornerRadius, Mesh, Painter, Pos2, Rect, Shape, TextureHandle, Vec2};
use std::f32::consts::TAU;
use std::time::{Duration, Instant};

// Seconds from the start. The sound in `make_sounds.py` has the same times.
/// The logo hits its full size, and the beaver's tail slaps down.
const LAND: f32 = 0.13;
/// Two rounds of six gnaws: when each begins, and the time between its gnaws.
const GNAWS: [(f32, f32); 2] = [(0.62, 0.100), (1.36, 0.090)];
const BREAK: f32 = 2.0;
/// The last piece has come loose.
const GONE: f32 = 2.66;
/// The menu starts to show behind the falling chips. Then comes the quack.
const FADE: f32 = 2.85;
const FADED: f32 = 3.5;
/// The last chip is off the screen.
const END: f32 = 5.0;
/// How long skipping takes.
const SKIP: f32 = 0.25;

/// The logo is cut into this many pieces each way, longer along the grain.
const ACROSS: usize = 26;
const DOWN: usize = 46;
/// How many times taller than the logo's height its width is.
const WIDE: f32 = 1236.0 / 1044.0;
/// From the camera to the logo, in heights of the logo like all distances here.
const CAMERA: f32 = 2.4;

type Solid = [f32; 3];

fn dot(a: Solid, b: Solid) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Solid, b: Solid) -> Solid {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn unit(a: Solid) -> Solid {
    let long = dot(a, a).sqrt().max(1e-6);
    a.map(|v| v / long)
}

/// Turns a point around an axis.
fn turn(p: Solid, axis: Solid, (sin, cos): (f32, f32)) -> Solid {
    let (c, d) = (cross(axis, p), dot(axis, p) * (1.0 - cos));
    [0, 1, 2].map(|i| p[i] * cos + c[i] * sin + axis[i] * d)
}

/// One piece of the logo.
struct Chip {
    /// When it comes loose.
    born: f32,
    /// Its middle, measured from the logo's middle.
    middle: Vec2,
    /// Its outline around that.
    edge: [Vec2; 6],
    thick: f32,
    speed: Solid,
    axis: Solid,
    spin: f32,
    /// Where its wood is in the grain, and how dark that piece is.
    grain: Pos2,
    tone: f32,
    /// Nothing but black or faint glow, so there's no picture to lose.
    dark: bool,
    /// Otherwise it just goes, which thins out the plain black ones.
    flies: bool,
}

/// Sawdust, which hangs in the air and catches the light.
struct Mote {
    born: f32,
    from: Vec2,
    speed: Vec2,
    size: f32,
    life: f32,
}

/// An out-of-focus chip right in front of the camera.
struct Near {
    born: f32,
    from: Vec2,
    speed: Vec2,
    size: f32,
    angle: f32,
    spin: f32,
    kind: usize,
}

pub struct Splash {
    /// Set once the sound is ready, so the two stay in step.
    began: Option<Instant>,
    made: Instant,
    skipped: Option<Instant>,
    /// The logo with the wood under it. One picture, so pieces of both can be
    /// drawn in any order.
    sheet: TextureHandle,
    /// Where each is in it.
    logo: Rect,
    wood: Rect,
    chips: Vec<Chip>,
    motes: Vec<Mote>,
    near: Vec<Near>,
}

impl Splash {
    pub fn new(ctx: &egui::Context) -> Self {
        let open = |bytes: &[u8]| image::load_from_memory(bytes).expect("built-in artwork is valid").to_rgba8();
        let (logo, wood) = (open(include_bytes!("../assets/studio.webp")), open(include_bytes!("../assets/wood.webp")));
        let chips = chips(&logo);
        let gap = 16;
        let (w, h) = (logo.width().max(wood.width()), logo.height() + gap + wood.height());
        let mut sheet = image::RgbaImage::new(w, h);
        image::imageops::replace(&mut sheet, &logo, 0, 0);
        image::imageops::replace(&mut sheet, &wood, 0, i64::from(logo.height() + gap));
        let part = |x: u32, y: u32, wide: u32, high: u32| {
            let size = vec2(w as f32, h as f32);
            Rect::from_min_size((vec2(x as f32, y as f32) / size).to_pos2(), vec2(wide as f32, high as f32) / size)
        };
        let options = egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));
        Self {
            began: None,
            made: Instant::now(),
            skipped: None,
            logo: part(0, 0, logo.width(), logo.height()),
            wood: part(0, logo.height() + gap, wood.width(), wood.height()),
            sheet: ctx.load_texture("splash", egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &sheet), options),
            motes: motes(&chips),
            near: near(),
            chips,
        }
    }

    fn age(&self) -> f32 {
        self.began.map_or(0.0, |at| at.elapsed().as_secs_f32())
    }

    /// Draws the part that fills the window. False once there's something to
    /// see behind it.
    pub fn covers(&mut self, ctx: &egui::Context) -> bool {
        if self.skipped.is_some() {
            return false;
        }
        ctx.request_repaint();
        if self.began.is_none() {
            if sound::ready() || self.made.elapsed() > Duration::from_millis(1200) {
                self.began = Some(Instant::now());
                sound::play(Effect::Studio);
            }
        } else if ctx.input(|i| i.pointer.any_pressed() || i.events.iter().any(|e| matches!(e, egui::Event::Key { pressed: true, .. }))) {
            self.skipped = Some(Instant::now());
            sound::stop(Effect::Studio);
        }
        let age = self.age();
        if age >= FADE {
            return false;
        }
        self.draw(ctx, age, 1.0);
        true
    }

    /// Draws what's left over the top of the menu. True when it's over.
    pub fn finish(&mut self, ctx: &egui::Context) -> bool {
        ctx.request_repaint();
        if let Some(at) = self.skipped {
            let left = 1.0 - at.elapsed().as_secs_f32() / SKIP;
            if left > 0.0 {
                top_layer(ctx).rect_filled(ctx.content_rect(), CornerRadius::ZERO, Color32::BLACK.gamma_multiply(left));
            }
            return left <= 0.0;
        }
        let age = self.age();
        self.draw(ctx, age, 1.0 - smooth((age - FADE) / (FADED - FADE)));
        age >= END
    }

    fn draw(&self, ctx: &egui::Context, age: f32, dark: f32) {
        let painter = top_layer(ctx);
        let area = ctx.content_rect();
        painter.rect_filled(area, CornerRadius::ZERO, Color32::BLACK.gamma_multiply(dark));
        if self.began.is_none() {
            return;
        }
        let tall = (area.height() * 0.74).min(area.width() * 0.7 / WIDE);
        // The camera creeps in, and jolts when something hits.
        let push = 1.0 + 0.035 * smooth(age / GONE);
        let view = View { center: area.center() + jolt(age) * tall, scale: tall * push, squash: land(age) };

        let mut mesh = Mesh::with_texture(self.sheet.id());
        self.glow(&mut mesh, &view, age, dark);
        if age < GONE {
            self.still(&mut mesh, &view, age);
            self.shine(&mut mesh, &view, age);
        }
        // Far to near.
        let mut loose: Vec<(f32, &Chip)> = self.chips.iter().filter(|c| c.flies && age >= c.born).map(|c| (c.at(age)[2], c)).collect();
        loose.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, chip) in loose {
            self.chip(&mut mesh, &view, chip, age, area);
        }
        self.dust(&mut mesh, &view, age);
        self.foreground(&mut mesh, &view, age);
        painter.add(Shape::mesh(mesh));
    }

    fn wood_at(&self, x: f32, y: f32) -> Pos2 {
        self.wood.min + vec2(x / 2.0, y) * self.wood.size()
    }

    /// The pictures on the right of the wood: three blurred chips and a soft dot.
    fn sprite(&self, number: usize) -> Rect {
        let size = self.wood.size() * vec2(0.25, 0.5);
        let corner = vec2(0.5 + 0.25 * (number % 2) as f32, 0.5 * (number / 2) as f32);
        Rect::from_min_size(self.wood.min + corner * self.wood.size(), size).shrink2(size * 0.01)
    }

    /// Green light behind the logo, which swells as it lands and as it breaks.
    fn glow(&self, mesh: &mut Mesh, view: &View, age: f32, dark: f32) {
        let pulse = |at: f32, fall: f32| if age < at { 0.0 } else { (-(age - at) * fall).exp() };
        let steady = smooth(age / 0.3) * (1.0 - smooth((age - BREAK) / 0.5));
        let green = (0.13 * steady + 0.20 * pulse(LAND, 5.0) + 0.16 * pulse(BREAK, 4.0)) * dark;
        mesh.add_rect_with_uv(Rect::from_center_size(view.center, vec2(2.5, 1.75) * view.scale), self.sprite(3), add(Color32::from_rgb(40, 235, 165), green));
        let warm = 0.26 * pulse(BREAK + 0.04, 2.6) * dark;
        mesh.add_rect_with_uv(Rect::from_center_size(view.center, vec2(2.1, 1.6) * view.scale), self.sprite(3), add(Color32::from_rgb(255, 176, 92), warm));
    }

    /// The pieces still in place.
    fn still(&self, mesh: &mut Mesh, view: &View, age: f32) {
        let whole = age < GNAWS[0].0;
        let light = Color32::WHITE.gamma_multiply(smooth(age / 0.07));
        if whole {
            let rect = Rect::from_center_size(view.center, vec2(WIDE, 1.0) * view.scale * view.squash);
            mesh.add_rect_with_uv(rect, self.logo, light);
            return;
        }
        for chip in self.chips.iter().filter(|c| age < c.born) {
            let spots = chip.edge.map(|e| (view.flat(chip.middle + e), self.logo_at(chip.middle + e)));
            fan(mesh, (view.flat(chip.middle), self.logo_at(chip.middle)), &spots, light, 0.0);
        }
    }

    fn logo_at(&self, spot: Vec2) -> Pos2 {
        let part = (spot / vec2(WIDE, 1.0) + Vec2::splat(0.5)).clamp(Vec2::ZERO, Vec2::splat(1.0));
        self.logo.min + part * self.logo.size()
    }

    /// A band of light sliding over the logo. It's the logo itself, drawn again
    /// brighter, so only the parts that would catch the light do.
    fn shine(&self, mesh: &mut Mesh, view: &View, age: f32) {
        let passed = (age - 0.22) / 0.42;
        if !(0.0..1.0).contains(&passed) {
            return;
        }
        let (columns, rows) = (48, 10);
        let band = -0.9 + 1.8 * smooth(passed);
        let first = mesh.vertices.len() as u32;
        for y in 0..=rows {
            for x in 0..=columns {
                let spot = vec2((x as f32 / columns as f32 - 0.5) * WIDE, y as f32 / rows as f32 - 0.5);
                let off = spot.x + spot.y * 0.45 - band;
                let bright = 0.85 * (-(off / 0.075).powi(2)).exp() + 0.25 * (-(off / 0.2).powi(2)).exp();
                mesh.vertices.push(Vertex { pos: view.flat(spot), uv: self.logo_at(spot), color: add(Color32::WHITE, bright) });
            }
        }
        for y in 0..rows {
            for x in 0..columns {
                let a = first + y * (columns + 1) + x;
                mesh.add_triangle(a, a + 1, a + columns + 1);
                mesh.add_triangle(a + 1, a + columns + 2, a + columns + 1);
            }
        }
    }

    fn chip(&self, mesh: &mut Mesh, view: &View, chip: &Chip, age: f32, area: Rect) {
        let flown = age - chip.born;
        let at = chip.at(age);
        let middle = view.solid(at);
        if at[2] > CAMERA * 0.72 || !area.expand(view.scale * 0.2).contains(middle) {
            return;
        }
        // Black pieces only matter once they've turned to wood.
        let shown = if chip.dark { smooth(flown / 0.12) } else { 1.0 };
        let angle = (chip.spin * flown * (1.0 - 0.25 * (flown / 2.0).min(1.0))).sin_cos();
        let rotate = |p: Solid| turn(p, chip.axis, angle);
        let place = |p: Solid| {
            let p = rotate(p);
            view.solid([at[0] + p[0], at[1] + p[1], at[2] + p[2]])
        };
        // It leaves as a flat picture, and the light takes hold as it goes.
        let settled = smooth(flown / 0.16);
        let lamp = unit([-0.45, -0.72, 0.62]);
        let lit = |normal: Solid, tone: f32, shade: f32| {
            let facing = dot(normal, lamp);
            // A little gleam when it flashes past the light.
            let light = (0.36 + 0.74 * facing.max(0.0) + 0.45 * facing.max(0.0).powi(14)) * tone;
            let light = (1.0 + (light - 1.0) * settled) * shade;
            let bright = |warm: f32| (255.0 * (light * warm).clamp(0.0, 1.0)) as u8;
            Color32::from_rgb(bright(1.0), bright(0.985), bright(0.96)).gamma_multiply(shown)
        };
        let out = rotate([0.0, 0.0, 1.0]);
        let toward = unit([-at[0], -at[1], CAMERA - at[2]]);
        let front = dot(out, toward) > 0.0;
        let half = chip.thick / 2.0;

        // The edges that face the camera: freshly torn, so paler.
        for i in 0..6 {
            let (a, b) = (chip.edge[i], chip.edge[(i + 1) % 6]);
            let along = b - a;
            let normal = rotate(unit([along.y, -along.x, 0.0]));
            if dot(normal, toward) <= 0.0 || settled < 0.05 {
                continue;
            }
            let color = lit(normal, chip.tone * 1.12, 0.92);
            let (u, v) = (chip.grain.x + a.x * 0.8, chip.grain.y);
            let first = mesh.vertices.len() as u32;
            for (p, z, uv) in [(a, half, vec2(0.0, 0.0)), (b, half, vec2(along.length() * 0.8, 0.0)), (b, -half, vec2(along.length() * 0.8, 0.02)), (a, -half, vec2(0.0, 0.02))] {
                mesh.vertices.push(Vertex { pos: place([p.x, p.y, z]), uv: self.wood_at(u + uv.x, v + uv.y), color });
            }
            mesh.add_triangle(first, first + 1, first + 2);
            mesh.add_triangle(first, first + 2, first + 3);
        }

        // Softens the edge by a pixel, once it's clear of its neighbors.
        let feather = 1.1 * settled;
        let z = if front { half } else { -half };
        let normal = if front { out } else { out.map(|v| -v) };
        let face = |uv: &dyn Fn(Vec2) -> Pos2| (((place([0.0, 0.0, z])), uv(Vec2::ZERO)), chip.edge.map(|e| (place([e.x, e.y, z]), uv(e))));
        let grain = |e: Vec2| self.wood_at(chip.grain.x + e.x * 0.8, chip.grain.y + e.y * 0.8);
        let (center, spots) = face(&grain);
        fan(mesh, center, &spots, lit(normal, chip.tone, 1.0), feather);
        if front && !chip.dark {
            // The picture wears off and leaves the wood.
            let left = 1.0 - smooth((flown - 0.10) / 0.42);
            if left > 0.0 {
                let (center, spots) = face(&|e| self.logo_at(chip.middle + e));
                fan(mesh, center, &spots, lit(normal, 1.0, 1.0).gamma_multiply(left), feather);
            }
        }
    }

    fn dust(&self, mesh: &mut Mesh, view: &View, age: f32) {
        for mote in &self.motes {
            let part = (age - mote.born) / mote.life;
            if !(0.0..1.0).contains(&part) {
                continue;
            }
            let t = age - mote.born;
            let spot = mote.from + mote.speed * (1.0 - (-t * 2.6).exp()) / 2.6 + vec2((t * 2.0 + mote.size * 900.0).sin() * 0.012, 0.055 * t * t);
            let size = mote.size * (0.6 + 1.1 * part) * view.scale;
            let bright = smooth(part / 0.08) * (1.0 - part).powf(1.5) * (0.0034 / mote.size).clamp(0.05, 0.6);
            mesh.add_rect_with_uv(Rect::from_center_size(view.flat(spot), Vec2::splat(size)), self.sprite(3), add(Color32::from_rgb(255, 205, 140), bright));
        }
    }

    fn foreground(&self, mesh: &mut Mesh, view: &View, age: f32) {
        for near in self.near.iter().filter(|n| age > n.born) {
            let t = age - near.born;
            let center = view.center + (near.from + near.speed * t + vec2(0.0, 2.0 * t * t)) * view.scale;
            let first = mesh.vertices.len();
            let light = Color32::from_gray(150).gamma_multiply(0.8 * smooth(t / 0.06));
            mesh.add_rect_with_uv(Rect::from_center_size(center, Vec2::splat(near.size * view.scale)), self.sprite(near.kind), light);
            let rotate = egui::emath::Rot2::from_angle(near.angle + near.spin * t);
            for v in &mut mesh.vertices[first..] {
                v.pos = center + rotate * (v.pos - center);
            }
        }
    }
}

/// Where things in the scene end up in the window.
struct View {
    center: Pos2,
    scale: f32,
    squash: Vec2,
}

impl View {
    /// Something in the plane of the logo.
    fn flat(&self, spot: Vec2) -> Pos2 {
        self.center + spot * self.scale * self.squash
    }

    fn solid(&self, p: Solid) -> Pos2 {
        let near = CAMERA / (CAMERA - p[2]).max(0.2);
        self.center + vec2(p[0], p[1]) * near * self.scale
    }
}

fn top_layer(ctx: &egui::Context) -> Painter {
    ctx.layer_painter(egui::LayerId::new(egui::Order::Debug, egui::Id::unique("splash")))
}

/// From 0 to 1, starting and stopping gently.
fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A color that adds light to what's behind it and covers nothing.
fn add(color: Color32, strength: f32) -> Color32 {
    let part = |v: u8| (f32::from(v) * strength.clamp(0.0, 1.0)) as u8;
    Color32::from_rgba_premultiplied(part(color.r()), part(color.g()), part(color.b()), 0)
}

/// A filled outline. `feather` is how far its edge fades out past it.
fn fan(mesh: &mut Mesh, center: (Pos2, Pos2), edge: &[(Pos2, Pos2); 6], color: Color32, feather: f32) {
    let first = mesh.vertices.len() as u32;
    for (pos, uv) in std::iter::once(&center).chain(edge) {
        mesh.vertices.push(Vertex { pos: *pos, uv: *uv, color });
    }
    for i in 0..6 {
        mesh.add_triangle(first, first + 1 + i, first + 1 + (i + 1) % 6);
    }
    if feather > 0.05 {
        for (pos, uv) in edge {
            let pos = *pos + (*pos - center.0).normalized() * feather;
            mesh.vertices.push(Vertex { pos, uv: *uv, color: Color32::TRANSPARENT });
        }
        for i in 0..6 {
            let (a, b) = (first + 1 + i, first + 1 + (i + 1) % 6);
            mesh.add_triangle(a, b, a + 6);
            mesh.add_triangle(b, b + 6, a + 6);
        }
    }
}

/// The logo's size as it lands. It overshoots, then wobbles like something with
/// weight to it, wider when it's shorter.
fn land(age: f32) -> Vec2 {
    let rise = smooth(age / LAND).powf(0.8);
    let since = (age - LAND).max(0.0);
    let ring = (-since * 8.5).exp();
    let size = if age < LAND { rise * 1.10 } else { 1.0 + 0.10 * ring * (since * 21.0).cos() };
    let stretch = if age < LAND { 0.10 * (1.0 - rise) } else { -0.055 * ring * (since * 27.0).sin() };
    vec2(size * (1.0 - stretch), size * (1.0 + stretch))
}

/// How far the picture is knocked aside by the landing, each gnaw and the break.
fn jolt(age: f32) -> Vec2 {
    let hit = |at: f32, size: f32, fall: f32| {
        let t = age - at;
        if t < 0.0 { Vec2::ZERO } else { vec2((t * 88.0).sin(), (t * 71.0 + 0.6).cos()) * size * (-t * fall).exp() }
    };
    let gnaws = (0..12).map(|i| hit(gnaw(i), if i % 2 == 0 { 0.0055 } else { 0.0035 }, 26.0));
    gnaws.fold(hit(LAND, 0.007, 14.0) + hit(BREAK, 0.021, 7.5), |a, b| a + b)
}

/// When each of the twelve gnaws starts.
fn gnaw(number: usize) -> f32 {
    let (start, gap) = GNAWS[number / 6];
    start + gap * (number % 6) as f32
}

/// Where each gnaw bites. Each round works its way into the left of the name.
fn bite(number: usize) -> (Vec2, f32) {
    let (round, step) = ((number / 6) as f32, (number % 6) as f32);
    let spot = vec2(-0.545 + 0.020 * step + 0.078 * round, 0.345 - 0.047 * step - 0.015 * round);
    (spot, 0.056 + 0.002 * step + 0.008 * round)
}

impl Chip {
    /// Where its middle is.
    fn at(&self, age: f32) -> Solid {
        fly(self.middle, self.speed, age - self.born)
    }
}

/// Thrown hard, slowed at once by the air, then falling.
fn fly(from: Vec2, speed: Solid, t: f32) -> Solid {
    let gone = (1.0 - (-t * 2.9).exp()) / 2.9;
    // Falling settles to a steady speed, since chips are light.
    let fall = 2.1 * (t - (1.0 - (-t * 1.5).exp()) / 1.5);
    [from.x + speed[0] * gone, from.y + speed[1] * gone + fall, speed[2] * gone]
}

fn random(low: f32, high: f32) -> f32 {
    low + fastrand::f32() * (high - low)
}

fn random_axis() -> Solid {
    // Mostly in the plane of the logo, so the chips flip over and show both sides.
    let angle = random(0.0, TAU);
    unit([angle.cos(), angle.sin(), random(-0.45, 0.45)])
}

fn chips(logo: &image::RgbaImage) -> Vec<Chip> {
    // Corners shared by neighbors, moved about so the pieces look torn. The
    // ones around the outside stay put.
    let cell = vec2(WIDE / ACROSS as f32, 1.0 / DOWN as f32);
    let mut corners = vec![[Vec2::ZERO; DOWN + 1]; ACROSS + 1];
    let mut bends = vec![[0.0_f32; DOWN]; ACROSS + 1];
    for (x, column) in corners.iter_mut().enumerate() {
        for (y, corner) in column.iter_mut().enumerate() {
            let free = vec2(f32::from(x > 0 && x < ACROSS), f32::from(y > 0 && y < DOWN));
            let wander = vec2(random(-0.36, 0.36), random(-0.24, 0.24)) * free;
            *corner = (vec2(x as f32, y as f32) + wander) * cell - vec2(WIDE, 1.0) / 2.0;
        }
        for bend in bends[x].iter_mut().filter(|_| x > 0 && x < ACROSS) {
            *bend = random(-0.24, 0.24) * cell.x;
        }
    }
    let seed = bite(11).0;
    let far = (vec2(WIDE / 2.0, -0.5) - seed).length();
    let mut chips = Vec::with_capacity(ACROSS * DOWN);
    for x in 0..ACROSS {
        for y in 0..DOWN {
            let (a, b, c, d) = (corners[x][y], corners[x + 1][y], corners[x + 1][y + 1], corners[x][y + 1]);
            let right = (b + c) / 2.0 + vec2(bends[x + 1][y], 0.0);
            let left = (a + d) / 2.0 + vec2(bends[x][y], 0.0);
            let middle = (a + b + c + d) / 4.0;
            let edge = [a, b, right, c, d, left].map(|p| p - middle);

            // The brightest it gets there says whether it's logo or background.
            let mut solid = 0;
            let brightest = [Vec2::ZERO, edge[0], edge[1], edge[3], edge[4]].into_iter().map(|e| {
                let part = (middle + e * 0.7) / vec2(WIDE, 1.0) + Vec2::splat(0.5);
                let at = |part: f32, side: u32| ((part * side as f32) as u32).min(side - 1);
                let [r, g, b, a] = logo.get_pixel(at(part.x, logo.width()), at(part.y, logo.height())).0;
                solid = solid.max(a);
                (u32::from(r.max(g).max(b)) * u32::from(a) / 255) as u8
            });
            let brightest = brightest.max().unwrap_or(0);
            if solid < 5 {
                continue;
            }
            let dark = brightest < 38;

            let bitten = (0..12).find(|&i| (middle - bite(i).0).length() < bite(i).1 * random(0.82, 1.1));
            let away = (middle - seed) / far;
            let chip = if let Some(i) = bitten {
                // Spat out to the left as the teeth come through.
                let speed = [random(-2.3, -0.3), random(-2.1, -0.2), random(-0.2, 1.3)];
                (gnaw(i) + random(0.025, 0.065), speed, random(9.0, 22.0))
            } else {
                // Slow to start and then all at once, like something giving way.
                let order = (away.length() + random(-0.07, 0.07)).clamp(0.0, 1.0);
                let born = BREAK + (GONE - BREAK) * order.powf(0.82);
                let out = away.normalized() * random(0.5, 2.4) + middle * 1.9;
                let speed = [out.x + random(-0.6, 0.6), out.y * 0.8 - random(0.5, 2.6), random(-1.6, 3.4)];
                (born, speed, random(5.0, 17.0))
            };
            chips.push(Chip {
                born: chip.0,
                middle,
                edge,
                thick: random(0.005, 0.0115),
                speed: chip.1,
                axis: random_axis(),
                spin: chip.2,
                grain: pos2(random(0.06, 0.94), random(0.05, 0.92)),
                // A few are bark.
                tone: if fastrand::f32() < 0.11 { random(0.42, 0.58) } else { random(0.86, 1.16) },
                dark,
                flies: !dark || (brightest >= 5 && fastrand::bool()),
            });
        }
    }
    chips
}

fn motes(chips: &[Chip]) -> Vec<Mote> {
    let puff = |chip: &Chip, slow: f32| Mote {
        born: chip.born + random(0.0, 0.05),
        from: chip.middle,
        speed: vec2(chip.speed[0], chip.speed[1]) * random(0.15, 0.8) * slow,
        size: if fastrand::f32() < 0.16 { random(0.06, 0.17) } else { random(0.006, 0.017) },
        life: random(0.7, 2.1),
    };
    chips.iter().filter(|c| c.born < BREAK || fastrand::f32() < 0.34).flat_map(|c| [puff(c, 1.0), puff(c, 0.5)]).collect()
}

fn near() -> Vec<Near> {
    (0..5)
        .map(|i| {
            let side = if i % 2 == 0 { -1.0 } else { 1.0 };
            Near {
                born: BREAK + 0.12 + 0.14 * i as f32,
                from: vec2(side * random(0.15, 0.7), random(0.35, 0.8)),
                speed: vec2(side * random(0.8, 2.0), -random(2.3, 3.3)),
                size: random(0.42, 0.8),
                angle: random(0.0, TAU),
                spin: random(-5.0, 5.0),
                kind: i % 3,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<Chip> {
        chips(&image::load_from_memory(include_bytes!("../assets/studio.webp")).unwrap().to_rgba8())
    }

    #[test]
    fn the_logo_lands_at_its_full_size_and_holds_still() {
        assert!(land(0.0).length() < 0.05);
        assert!((land(LAND).y - 1.1).abs() < 0.01);
        assert!((land(0.6) - Vec2::splat(1.0)).length() < 0.01);
        assert!(jolt(0.0) == Vec2::ZERO && jolt(END).length() < 0.001);
    }

    #[test]
    fn bites_come_off_before_the_rest() {
        let chips = all();
        let bitten = chips.iter().filter(|c| c.born < BREAK).count();
        assert!((25..250).contains(&bitten), "{bitten} of {}", chips.len());
        let biting = (0..12).filter(|&i| chips.iter().any(|c| (gnaw(i)..gnaw(i) + 0.07).contains(&c.born))).count();
        assert!(biting >= 10, "only {biting} gnaws took anything off");
        assert!(gnaw(11) + 0.08 < BREAK && chips.iter().all(|c| c.born <= GONE));
    }

    #[test]
    fn everything_is_out_of_sight_by_the_end() {
        // The bottom of the window is at most 0.68 below the logo's middle.
        for chip in all().iter().filter(|c| c.flies) {
            let [_, y, z] = chip.at(END);
            assert!(y * CAMERA / (CAMERA - z) > 0.72, "a chip is still at {y}");
        }
    }

    #[test]
    fn turning_keeps_a_piece_the_same_size() {
        let p = turn([0.3, -0.2, 0.1], random_axis(), 1.3_f32.sin_cos());
        assert!((dot(p, p) - 0.14).abs() < 1e-4);
        assert_eq!(turn([1.0, 2.0, 3.0], [0.0, 0.0, 1.0], 0.0_f32.sin_cos()), [1.0, 2.0, 3.0]);
    }
}
