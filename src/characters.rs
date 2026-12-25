//! The character lists.
//!
//! Both are compiled in. A host can use their own list instead by putting an
//! edited copy next to the program, named `my-characters.json` or
//! `my-history.json`. The different name keeps an old copy of a built-in list
//! from hiding the characters added by an update.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pack {
    PopCulture,
    History,
}

impl Pack {
    fn file(self) -> &'static str {
        match self {
            Self::PopCulture => "my-characters.json",
            Self::History => "my-history.json",
        }
    }

    fn built_in(self) -> &'static str {
        match self {
            Self::PopCulture => include_str!("../characters.json"),
            Self::History => include_str!("../history.json"),
        }
    }
}

pub fn program_folder() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.to_path_buf())
}

/// Looks beside the program, in the current folder (for `cargo run`), and in
/// the `identity-crisis` folder in Documents, so the program also works when
/// it is run straight from Downloads or the desktop.
pub fn find_file(name: &str) -> Option<PathBuf> {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
    let documents = home.map(|home| PathBuf::from(home).join("Documents/identity-crisis"));
    [program_folder(), std::env::current_dir().ok(), documents]
        .into_iter()
        .flatten()
        .map(|folder| folder.join(name))
        .find(|path| path.exists())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Question {
    pub id: String,
    pub text: String,
    /// How a player would ask it about themselves.
    #[serde(default)]
    pub say: Option<String>,
    /// Only suggested when everyone in the round has this tag.
    #[serde(default)]
    pub needs: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Category {
    pub name: String,
    pub questions: Vec<Question>,
}

/// What a round can be about: everyone with this tag.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Group {
    pub name: String,
    pub tag: String,
    /// From the history list. The host can choose it, but it never comes up
    /// at random.
    #[serde(default)]
    pub extra: bool,
}

/// Starts every tag and question id from the history list, and is itself a tag
/// that everyone on that list has.
const EXTRA: &str = "h:";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Character {
    pub name: String,
    /// Other names that count as a correct guess.
    #[serde(default)]
    pub aliases: Vec<String>,
    pub about: String,
    /// Label and value, such as "Year created" and "1981".
    #[serde(default)]
    pub details: Vec<(String, String)>,
    /// The ids of questions whose answer is yes, and the tags of the groups
    /// this character belongs to.
    pub yes: Vec<String>,
}

impl Character {
    pub fn has(&self, tag: &str) -> bool {
        self.yes.iter().any(|t| t == tag)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Database {
    #[serde(default)]
    pub groups: Vec<Group>,
    pub categories: Vec<Category>,
    pub characters: Vec<Character>,
    /// How many of the characters are on the main list. They come first.
    #[serde(skip)]
    main: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Match {
    Found(usize),
    /// Fits several characters equally well.
    Unclear,
    Unknown,
}

impl Database {
    pub fn built_in(pack: Pack) -> Self {
        Self::parse(pack.built_in()).expect("the built-in lists are valid")
    }

    pub fn load(pack: Pack) -> Result<Self, String> {
        let Some(path) = find_file(pack.file()) else { return Ok(Self::built_in(pack)) };
        let text = std::fs::read_to_string(&path).map_err(|e| format!("Could not read {}: {e}", path.display()))?;
        Self::parse(&text).map_err(|e| format!("There is a problem in {}: {e}", path.display()))
    }

    /// Both lists together.
    pub fn load_all() -> Result<Self, String> {
        let mut db = Self::load(Pack::PopCulture)?;
        db.add_extras(Self::load(Pack::History)?);
        Ok(db)
    }

    /// Adds the history list. Its tags and questions are marked, because the
    /// two lists don't answer each other's questions.
    fn add_extras(&mut self, extras: Self) {
        let mark = |tag: &str| format!("{EXTRA}{tag}");
        for mut category in extras.categories {
            for q in &mut category.questions {
                q.id = mark(&q.id);
                q.needs = q.needs.as_deref().map(mark);
            }
            self.categories.push(category);
        }
        for g in extras.groups {
            let taken = self.groups.iter().any(|other| other.name == g.name);
            let name = if taken { format!("{} in history", g.name) } else { g.name };
            self.groups.push(Group { name, tag: mark(&g.tag), extra: true });
        }
        for mut c in extras.characters {
            c.yes = c.yes.iter().map(|tag| mark(tag)).chain([EXTRA.to_string()]).collect();
            let name = simplify(&c.name);
            match self.characters.iter_mut().find(|other| simplify(&other.name) == name) {
                Some(same) => same.yes.append(&mut c.yes),
                None => self.characters.push(c),
            }
        }
    }

    /// Everyone on the main list, or on the history list.
    pub fn everyone(&self, extra: bool) -> Vec<usize> {
        if extra { self.members(EXTRA) } else { (0..self.main).collect() }
    }

    pub fn is_extra(question: &Question) -> bool {
        question.id.starts_with(EXTRA)
    }

    pub fn names(&self) -> Vec<String> {
        self.characters.iter().map(|c| c.name.clone()).collect()
    }

    /// Every question, in the order used for question numbers.
    pub fn questions(&self) -> impl Iterator<Item = &Question> {
        self.categories.iter().flat_map(|c| &c.questions)
    }

    pub fn members(&self, tag: &str) -> Vec<usize> {
        (0..self.characters.len()).filter(|&i| self.characters[i].has(tag)).collect()
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        // Notepad can save a byte order mark, which JSON does not allow.
        let text = text.trim_start_matches('\u{feff}');
        let mut db: Self = serde_json::from_str(text).map_err(|e| e.to_string())?;
        db.main = db.characters.len();
        db.check()?;
        Ok(db)
    }

    fn check(&self) -> Result<(), String> {
        let mut ids = HashSet::new();
        if let Some(q) = self.questions().find(|q| !ids.insert(q.id.as_str())) {
            return Err(format!("two questions share the id \"{}\"", q.id));
        }
        if self.characters.len() < 2 {
            return Err("it needs at least two characters".into());
        }
        let mut names = HashSet::new();
        if let Some(c) = self.characters.iter().find(|c| !names.insert(simplify(&c.name))) {
            return Err(format!("\"{}\" is listed twice", c.name));
        }
        if let Some(g) = self.groups.iter().find(|g| self.members(&g.tag).is_empty()) {
            return Err(format!("the category \"{}\" has no characters", g.name));
        }
        Ok(())
    }

    /// Facts that hint at who someone is without saying their name. Ones that
    /// most of `rivals` share come last, because they give nothing away.
    pub fn hints(&self, character: usize, rivals: &[usize]) -> Vec<String> {
        let c = &self.characters[character];
        let words = |text: &str| -> Vec<String> { text.split_whitespace().map(simplify).filter(|w| !w.is_empty()).collect() };
        let names: Vec<String> = std::iter::once(&c.name).chain(&c.aliases).flat_map(|n| words(n).into_iter().chain([simplify(n)])).collect();
        let gives_away = |text: &str| {
            let (whole, parts) = (simplify(text), words(text));
            names.iter().any(|name| match name.as_str() {
                "the" | "of" | "and" | "a" | "in" | "mr" | "to" | "i" | "you" => false,
                // Short names turn up inside ordinary words.
                short if short.len() < 4 => parts.iter().any(|w| w == short),
                long => whole.contains(long),
            })
        };
        // Years and who drew them rarely help anyone.
        let dull = |label: &str| matches!(label, "Created by" | "Performer" | "Type of media" | "Year created" | "Born");
        let common = |fact: &(String, String)| rivals.iter().filter(|&&r| self.characters[r].details.contains(fact)).count() * 2 > rivals.len();
        let mut facts: Vec<&(String, String)> = c.details.iter().filter(|(_, value)| !gives_away(value)).collect();
        fastrand::shuffle(&mut facts);
        facts.sort_by_key(|fact| dull(&fact.0) || (rivals.len() > 1 && common(fact)));
        let mut hints: Vec<String> = facts.iter().map(|(label, value)| format!("{label}: {value}")).collect();
        if !c.about.is_empty() && !gives_away(&c.about) {
            // Better than a dull fact, but not than a good one.
            let good = facts.iter().take_while(|f| !dull(&f.0) && !(rivals.len() > 1 && common(f))).count();
            hints.insert(good, c.about.clone());
        }
        hints
    }

    /// Works out who on the main or the history list a typed guess means,
    /// allowing nicknames and small typos.
    pub fn find(&self, guess: &str, extra: bool) -> Match {
        let guess = simplify(guess);
        if guess.is_empty() {
            return Match::Unknown;
        }
        // Full names and nicknames, then single words that fit only one
        // character, such as "Hermione" or "Flintstone".
        let mut known: Vec<(String, usize)> = Vec::new();
        let listed: Vec<(usize, &Character)> = self.everyone(extra).into_iter().map(|i| (i, &self.characters[i])).collect();
        for &(i, c) in &listed {
            known.extend(std::iter::once(&c.name).chain(&c.aliases).map(|n| (simplify(n), i)));
        }
        if let Some((_, i)) = known.iter().find(|(name, _)| *name == guess) {
            return Match::Found(*i);
        }
        let mut words: HashMap<String, Option<usize>> = HashMap::new();
        for &(i, c) in &listed {
            for word in c.name.split([' ', '-']).map(simplify).filter(|w| w.chars().count() >= 4) {
                words.entry(word).and_modify(|only| *only = only.filter(|o| *o == i)).or_insert(Some(i));
            }
        }
        match words.get(&guess) {
            Some(Some(i)) => return Match::Found(*i),
            Some(None) => return Match::Unclear,
            None => known.extend(words.into_iter().filter_map(|(w, only)| Some((w, only?)))),
        }
        let mut best = (usize::MAX, HashSet::new());
        for (name, i) in &known {
            // Longer names can absorb more typos.
            let allowed = match name.chars().count() {
                0..=3 => 0,
                4..=7 => 1,
                8..=12 => 2,
                _ => 3,
            };
            let typos = typos(&guess, name);
            if typos <= allowed && typos <= best.0 {
                if typos < best.0 {
                    best = (typos, HashSet::new());
                }
                best.1.insert(*i);
            }
        }
        match best.1.len() {
            0 => Match::Unknown,
            1 => Match::Found(best.1.into_iter().next().unwrap()),
            _ => Match::Unclear,
        }
    }
}

/// "Spider-Man", "spiderman" and "SPIDER MAN" all match, as do "Beyoncé" and
/// "beyonce", and "The Joker" and "Joker".
pub fn simplify(name: &str) -> String {
    let lower = name.trim().to_lowercase().replace('_', " ");
    let lower = lower.strip_prefix("the ").unwrap_or(&lower);
    lower
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ä' | 'ã' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            other => other,
        })
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// Counts missing, extra, wrong and swapped letters.
fn typos(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.len().abs_diff(b.len()) > 3 {
        return usize::MAX;
    }
    let mut d = vec![vec![0; b.len() + 1]; a.len() + 1];
    for i in 0..=a.len() {
        for j in 0..=b.len() {
            d[i][j] = if i == 0 || j == 0 {
                i + j
            } else {
                let mut least = (d[i - 1][j] + 1).min(d[i][j - 1] + 1).min(d[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1]));
                if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                    least = least.min(d[i - 2][j - 2] + 1);
                }
                least
            };
        }
    }
    d[a.len()][b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_lists_are_big_enough() {
        for (pack, characters, least) in [(Pack::PopCulture, 240, 15), (Pack::History, 50, 12)] {
            let db = Database::built_in(pack);
            assert!(db.characters.len() >= characters);
            assert!(db.questions().all(|q| q.say.is_some()));
            for g in &db.groups {
                assert!(db.members(&g.tag).len() >= least, "{} is too small", g.name);
            }
        }
    }

    #[test]
    fn guesses_allow_typos_and_nicknames() {
        let db = Database::built_in(Pack::PopCulture);
        for (guess, name) in [
            ("spiderman", "Spider-Man"),
            ("spidermn", "Spider-Man"),
            ("Peter Parker", "Spider-Man"),
            ("the rock", "Dwayne Johnson"),
            ("shaq", "Shaquille O'Neal"),
            ("Beyonce", "Beyoncé"),
            ("homer", "Homer Simpson"),
            ("homr simpson", "Homer Simpson"),
            ("darth vadar", "Darth Vader"),
            ("maroi", "Mario"),
            ("wario", "Wario"),
            ("pickachu", "Pikachu"),
            ("arnold swarzenegger", "Arnold Schwarzenegger"),
            ("BABY YODA", "Grogu"),
            ("joker", "The Joker"),
        ] {
            match db.find(guess, false) {
                Match::Found(i) => assert_eq!(db.characters[i].name, name, "for {guess}"),
                other => panic!("{guess}: {other:?}"),
            }
        }
        for guess in ["", "asdfgh", "bob the builder", "x"] {
            assert_eq!(db.find(guess, false), Match::Unknown, "for {guess}");
        }
        assert_eq!(db.find("simpson", false), Match::Unclear);
        // Every name has to be accepted as itself.
        for (i, c) in db.characters.iter().enumerate() {
            assert_eq!(db.find(&c.name, false), Match::Found(i), "{}", c.name);
        }
    }

    #[test]
    fn history_joins_the_main_list_without_mixing_with_it() {
        let main = Database::built_in(Pack::PopCulture);
        let history = Database::built_in(Pack::History);
        let mut db = main.clone();
        db.add_extras(history.clone());
        db.check().unwrap();
        assert_eq!(db.names()[..main.characters.len()], main.names());
        assert_eq!(db.everyone(false).len(), main.characters.len());
        assert_eq!(db.everyone(true).len(), history.characters.len());
        let mut names = HashSet::new();
        assert!(db.groups.iter().all(|g| names.insert(&g.name)), "every category has its own name");
        for (old, new) in history.groups.iter().zip(&db.groups[main.groups.len()..]) {
            assert!(new.extra);
            let who = |db: &Database, tag: &str| -> HashSet<String> {
                db.members(tag).into_iter().map(|i| db.characters[i].name.clone()).collect()
            };
            assert_eq!(who(&history, &old.tag), who(&db, &new.tag));
        }
        for i in db.everyone(true) {
            assert_eq!(db.find(&db.characters[i].name, true), Match::Found(i));
        }
        assert_eq!(db.find("Abraham Lincoln", false), Match::Unknown);
        assert_eq!(db.find("Spider-Man", true), Match::Unknown);
    }

    #[test]
    fn everyone_has_a_hint_that_keeps_their_name_secret() {
        for pack in [Pack::PopCulture, Pack::History] {
            let db = Database::built_in(pack);
            let everyone = db.everyone(false);
            for i in everyone.iter().copied() {
                let c = &db.characters[i];
                let hints = db.hints(i, &everyone);
                assert!(!hints.is_empty(), "{} has no hint", c.name);
                if std::env::var_os("SHOW_HINTS").is_some() {
                    println!("{}\t{}", c.name, hints[0]);
                }
                for hint in hints {
                    let fact = simplify(hint.split_once(": ").map_or(hint.as_str(), |(_, value)| value));
                    let name = simplify(&c.name);
                    // "Planet" doesn't give away E.T.
                    assert!(if name.len() < 4 { fact != name } else { !fact.contains(&name) }, "{}: {hint}", c.name);
                }
            }
        }
    }
}
