//! Character pictures.
//!
//! The game ships without any. The host adds them on the Pictures screen, which
//! saves to the `pictures` folder, or puts files named after the characters in
//! the `characters` folder. Either can have folders inside it. Players
//! receive a smaller copy of each one as they are allowed to see it.

use crate::characters::{find_file, program_folder, simplify};
use base64::{prelude::BASE64_STANDARD, Engine};
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageReader, Limits, RgbaImage};
use std::collections::HashMap;
use std::io::{self, Cursor};
use std::path::{Path, PathBuf};

const FOLDER: &str = "pictures";
/// A ready-made set. Pictures added in the game are used ahead of these.
const SET: &str = "characters";
/// Pictures that were replaced or removed go here, so nothing is lost.
const OLD: &str = "_removed";
const TYPES: [&str; 6] = ["png", "jpg", "jpeg", "webp", "gif", "bmp"];
/// Longest side of the copy sent to players.
const SIZE: u32 = 720;

fn existing_folder() -> Option<PathBuf> {
    if cfg!(test) {
        // Keeps the tests away from anyone's real pictures.
        let folder = std::env::temp_dir().join(format!("identity-crisis-pictures-{}", std::process::id()));
        return Some(folder);
    }
    find_file(FOLDER)
}

fn folder() -> io::Result<PathBuf> {
    let folder = existing_folder().unwrap_or_else(|| program_folder().unwrap_or_default().join(FOLDER));
    std::fs::create_dir_all(&folder)?;
    Ok(folder)
}

/// Finds the picture file for each character that has one.
pub fn find(names: &[String]) -> HashMap<usize, PathBuf> {
    let known: HashMap<String, usize> = names.iter().enumerate().map(|(i, n)| (simplify(n), i)).collect();
    let mut found = HashMap::new();
    for path in all_files() {
        if let Some(i) = picture_name(&path).and_then(|name| known.get(&name)) {
            found.entry(*i).or_insert(path);
        }
    }
    found
}

/// Where the host's choice of folder is remembered between games.
fn choice_file() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA").map(PathBuf::from);
    let base = base.or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")))?;
    Some(base.join("identity-crisis").join("characters-folder.txt"))
}

/// The folder the host picked, if it still exists.
fn chosen_folder() -> Option<PathBuf> {
    let text = std::fs::read_to_string(choice_file()?).ok()?;
    Some(PathBuf::from(text.trim())).filter(|folder| folder.is_dir())
}

/// Uses this folder of pictures from now on.
pub fn choose_folder(folder: &Path) -> io::Result<()> {
    let file = choice_file().ok_or(io::ErrorKind::NotFound)?;
    std::fs::create_dir_all(file.parent().unwrap_or(Path::new(".")))?;
    std::fs::write(file, folder.to_string_lossy().as_bytes())
}

/// Every file in both folders, with the game's own pictures first.
fn all_files() -> Vec<PathBuf> {
    fn collect(folder: &Path, depth: usize, files: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(folder) else { return };
        let mut paths: Vec<PathBuf> = entries.filter_map(|e| Some(e.ok()?.path())).collect();
        paths.sort();
        for path in paths {
            if path.is_file() {
                files.push(path);
            } else if depth > 0 && path.file_name().is_some_and(|name| name != OLD) {
                collect(&path, depth - 1, files);
            }
        }
    }
    let mut files = Vec::new();
    let set = if cfg!(test) {
        existing_folder().map(|f| f.with_extension("set"))
    } else {
        chosen_folder().or_else(|| find_file(SET))
    };
    for folder in [existing_folder(), set].into_iter().flatten() {
        collect(&folder, 3, &mut files);
    }
    files
}

/// The simplified name of a picture file, or `None` for other files.
fn picture_name(path: &Path) -> Option<String> {
    let kind = path.extension()?.to_str()?.to_lowercase();
    if !TYPES.contains(&kind.as_str()) {
        return None;
    }
    let name = simplify(path.file_stem()?.to_str()?);
    // "Steve" alone says little, so his file is often named this way.
    Some(if name == "steveminecraft" { "steve".into() } else { name })
}

/// Which character a file is named after.
pub fn match_file(names: &[String], path: &Path) -> Option<usize> {
    let wanted = picture_name(path)?;
    names.iter().position(|n| simplify(n) == wanted)
}

/// Makes the pictures folder if needed, with a list of the file names to use.
pub fn prepare_folder(names: &[String]) -> io::Result<PathBuf> {
    let folder = folder()?;
    let mut text = String::from(
        "Pictures in this folder are matched to characters by file name.\r\n\
         PNG, JPG, WEBP, GIF and BMP files all work.\r\n\r\n",
    );
    for name in names {
        text.push_str(&format!("{}.png\r\n", file_name(name)));
    }
    std::fs::write(folder.join("_picture names.txt"), text)?;
    Ok(folder)
}

/// Windows does not allow some characters in file names. Matching ignores them.
fn file_name(name: &str) -> String {
    let name: String = name.chars().filter(|c| !r#"<>:"/\|?*"#.contains(*c)).collect();
    name.trim_end_matches('.').to_string()
}

fn open(path: &Path) -> Result<DynamicImage, String> {
    // Goes by the contents, since downloaded pictures often have the wrong extension.
    ImageReader::open(path)
        .and_then(ImageReader::with_guessed_format)
        .map_err(|e| e.to_string())?
        .decode()
        .map(trim)
        .map_err(|_| "That file isn't a picture the game can read. Try PNG or JPG.".to_string())
}

/// Cuts off see-through edges, which would otherwise show as blank bars.
fn trim(picture: DynamicImage) -> DynamicImage {
    if !picture.color().has_alpha() {
        return picture;
    }
    let pixels = picture.to_rgba8();
    let (mut left, mut top, mut right, mut bottom) = (u32::MAX, u32::MAX, 0, 0);
    for (x, y, pixel) in pixels.enumerate_pixels() {
        if pixel[3] > 24 {
            (left, right) = (left.min(x), right.max(x));
            (top, bottom) = (top.min(y), bottom.max(y));
        }
    }
    if left > right {
        return picture; // nothing but see-through
    }
    picture.crop_imm(left, top, right - left + 1, bottom - top + 1)
}

/// Copies a dropped file in as this character's picture.
pub fn add_file(name: &str, source: &Path) -> Result<(), String> {
    let picture = open(source)?;
    add(name, &picture)
}

/// Saves a pasted image as this character's picture.
pub fn add_pixels(name: &str, width: usize, height: usize, rgba: Vec<u8>) -> Result<(), String> {
    let picture = RgbaImage::from_raw(width as u32, height as u32, rgba).ok_or("That image could not be read.")?;
    add(name, &picture.into())
}

fn add(name: &str, picture: &DynamicImage) -> Result<(), String> {
    let problem = |e: &dyn std::fmt::Display| format!("Could not save the picture: {e}");
    let folder = folder().map_err(|e| problem(&e))?;
    // Written under a temporary name first, so a failure can't lose the old one.
    let fresh = folder.join("_new.png");
    let picture = if picture.width().max(picture.height()) > 1600 { &picture.thumbnail(1600, 1600) } else { picture };
    picture.to_rgba8().save(&fresh).map_err(|e| problem(&e))?;
    remove(name).map_err(|e| problem(&e))?;
    std::fs::rename(&fresh, folder.join(format!("{}.png", file_name(name)))).map_err(|e| problem(&e))
}

/// Moves this character's picture out of the way.
pub fn remove(name: &str) -> io::Result<()> {
    let folder = folder()?;
    let names = [name.to_string()];
    for path in all_files() {
        if match_file(&names, &path).is_some() {
            let old = folder.join(OLD);
            std::fs::create_dir_all(&old)?;
            let file = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let free = (1..).map(|n| old.join(format!("{n} {file}"))).find(|p| !p.exists()).unwrap();
            std::fs::rename(&path, free)?;
        }
    }
    Ok(())
}

pub fn thumbnail(path: &Path) -> Option<RgbaImage> {
    Some(open(path).ok()?.thumbnail(180, 180).to_rgba8())
}

/// Shrinks a picture file and encodes it for sending.
pub fn encode(path: &Path) -> Option<String> {
    let picture = open(path).ok()?;
    let small = if picture.width().max(picture.height()) > SIZE { picture.thumbnail(SIZE, SIZE) } else { picture }.to_rgba8();
    // JPEG has no transparency, so put cut-out pictures on a light backdrop.
    let mut flat = image::RgbImage::new(small.width(), small.height());
    for (to, from) in flat.pixels_mut().zip(small.pixels()) {
        let alpha = u32::from(from[3]);
        for i in 0..3 {
            to[i] = ((u32::from(from[i]) * alpha + 0xE6 * (255 - alpha)) / 255) as u8;
        }
    }
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 82).encode_image(&flat).ok()?;
    Some(BASE64_STANDARD.encode(jpeg))
}

/// The width and height of a player's own picture.
pub const AVATAR: u32 = 160;
/// The most letters a player's picture can take to send.
pub const AVATAR_LETTERS: usize = 24_000;

/// Shrinks a player's own picture to a small square and encodes it for sending.
pub fn encode_avatar(bytes: &[u8]) -> Option<String> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    reader.limits(limits);
    let small = reader.decode().ok()?.resize_to_fill(AVATAR, AVATAR, image::imageops::FilterType::Triangle).to_rgba8();
    let mut flat = image::RgbImage::new(AVATAR, AVATAR);
    for (to, from) in flat.pixels_mut().zip(small.pixels()) {
        for i in 0..3 {
            to[i] = ((u32::from(from[i]) * u32::from(from[3]) + 0x2B * (255 - u32::from(from[3]))) / 255) as u8;
        }
    }
    [88, 75, 55, 35].into_iter().find_map(|quality| {
        let mut jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpeg, quality).encode_image(&flat).ok()?;
        Some(BASE64_STANDARD.encode(jpeg)).filter(|text| text.len() <= AVATAR_LETTERS)
    })
}

/// Opens another player's picture, refusing anything oversized.
pub fn decode_avatar(text: &str) -> Option<RgbaImage> {
    if text.len() > AVATAR_LETTERS { None } else { decode_within(text, AVATAR) }
}

/// Opens a picture received from a host, refusing anything oversized.
pub fn decode(text: &str) -> Option<RgbaImage> {
    decode_within(text, SIZE)
}

fn decode_within(text: &str, side: u32) -> Option<RgbaImage> {
    let bytes = BASE64_STANDARD.decode(text).ok()?;
    let mut reader = ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Jpeg);
    let mut limits = Limits::default();
    limits.max_image_width = Some(side);
    limits.max_image_height = Some(side);
    reader.limits(limits);
    Some(reader.decode().ok()?.to_rgba8())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_busy_avatar_still_fits() {
        let mut noise = RgbaImage::new(300, 200);
        noise.pixels_mut().for_each(|p| *p = image::Rgba([fastrand::u8(..), fastrand::u8(..), fastrand::u8(..), 255]));
        let mut png = Vec::new();
        noise.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let sent = encode_avatar(&png).unwrap();
        assert_eq!(decode_avatar(&sent).unwrap().dimensions(), (AVATAR, AVATAR));
        assert!(encode_avatar(b"nope").is_none());
        // A bigger picture than any copy of the game would send.
        let mut jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpeg, 20).encode_image(&image::RgbImage::new(400, 400)).unwrap();
        assert!(decode_avatar(&BASE64_STANDARD.encode(jpeg)).is_none());
    }

    #[test]
    fn a_picture_survives_the_trip() {
        let path = std::env::temp_dir().join(format!("identity-crisis-{}.png", std::process::id()));
        RgbaImage::from_pixel(1440, 960, image::Rgba([200, 40, 40, 255])).save(&path).unwrap();
        let got = decode(&encode(&path).unwrap()).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!((got.width(), got.height()), (720, 480));
        assert!(got.get_pixel(5, 5)[0] > 180);
        assert!(decode("not a picture").is_none());
    }

    #[test]
    fn see_through_edges_are_trimmed() {
        let mut picture = RgbaImage::new(100, 100);
        for (x, _, pixel) in picture.enumerate_pixels_mut() {
            if (30..70).contains(&x) {
                *pixel = image::Rgba([9, 9, 9, 255]);
            }
        }
        let cut = trim(picture.into());
        assert_eq!((cut.width(), cut.height()), (40, 100));
        assert_eq!(trim(RgbaImage::new(5, 5).into()).width(), 5);
    }

    #[test]
    fn pictures_can_be_added_replaced_and_removed() {
        let names = vec!["E.T.".to_string(), "Mario".to_string()];
        add_pixels("E.T.", 2, 2, vec![9; 16]).unwrap();
        add_pixels("E.T.", 3, 3, vec![9; 36]).unwrap();
        let found = find(&names);
        assert_eq!(found.len(), 1);
        assert_eq!(thumbnail(&found[&0]).unwrap().width(), 180);
        assert!(add_file("Mario", Path::new("Cargo.toml")).is_err());
        remove("E.T.").unwrap();
        assert!(find(&names).is_empty());
        assert_eq!(match_file(&names, Path::new("x/mario.JPG")), Some(1));
        // A ready-made set, sorted into folders.
        let set = folder().unwrap().with_extension("set");
        std::fs::create_dir_all(set.join("video_games")).unwrap();
        let ready = set.join("video_games/mario.png");
        RgbaImage::from_pixel(4, 4, image::Rgba([1, 2, 3, 255])).save(&ready).unwrap();
        assert_eq!(find(&names)[&1], ready);
        // One added in the game takes over.
        add_pixels("Mario", 2, 2, vec![9; 16]).unwrap();
        assert!(find(&names)[&1].starts_with(folder().unwrap()));
        remove("Mario").unwrap();
        assert!(find(&names).is_empty());
        std::fs::remove_dir_all(folder().unwrap()).unwrap();
        std::fs::remove_dir_all(set).unwrap();
    }

    #[test]
    fn underscored_file_names_match() {
        use crate::characters::{Database, Pack};
        let list = std::env::var("PICTURE_STEMS").ok().and_then(|p| std::fs::read_to_string(p).ok());
        let list = list.unwrap_or("the_flash e_t steve_minecraft shaquille_oneal beyonce c_3po".into());
        let names = Database::built_in(Pack::PopCulture).names();
        let history = Database::built_in(Pack::History).names();
        let mut used = std::collections::HashSet::new();
        for stem in list.split_whitespace() {
            let path = PathBuf::from(format!("{stem}.png"));
            let hits = [match_file(&names, &path).map(|i| &names[i]), match_file(&history, &path).map(|i| &history[i])];
            assert!(hits.iter().any(Option::is_some), "{stem} matches nobody");
            used.extend(hits.into_iter().flatten());
        }
        println!("without: {:?}", names.iter().chain(&history).filter(|n| !used.contains(n)).collect::<Vec<_>>());
    }
}
