// SPDX-License-Identifier: GPL-3.0-or-later

//! What the user has set, kept in a TOML file.
//!
//! The file can be damaged, edited by hand, or come from another version.
//! What cannot be read is left out, and a copy of the file is kept.

use std::{
    cell::{Ref, RefCell},
    collections::BTreeMap,
    fs, io,
    io::Write,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use wavewalk_core::{Field, Filter, Grouping, Row, Thresholds};

use crate::antenna::Antennas;

/// Raise this when older versions would misunderstand the file.
const VERSION: i64 = 1;
pub const DEFAULT_LAYOUT: &str = "Default";
const MAX_WIDTH: i32 = 2000;
/// More than anyone needs, but not without limit.
const MAX_FILE_SIZE: u64 = 4 << 20;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedFilter {
    pub name: String,
    pub filter: Filter,
}

/// Marks networks in the table. The first rule that matches counts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    pub name: String,
    pub color: RuleColor,
    pub filter: Filter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RuleColor {
    Yellow,
    Orange,
    Red,
    Purple,
    Blue,
    Green,
}

impl RuleColor {
    pub const ALL: [Self; 6] = [
        Self::Yellow,
        Self::Orange,
        Self::Red,
        Self::Purple,
        Self::Blue,
        Self::Green,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Yellow => "Yellow",
            Self::Orange => "Orange",
            Self::Red => "Red",
            Self::Purple => "Purple",
            Self::Blue => "Blue",
            Self::Green => "Green",
        }
    }
}

/// Which columns the table shows, in this order.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Layout {
    pub name: String,
    pub columns: Vec<Field>,
    /// In pixels, only for columns whose width was set.
    pub widths: BTreeMap<Field, i32>,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            name: DEFAULT_LAYOUT.into(),
            columns: Field::ALL
                .into_iter()
                .take(Field::DEFAULT_COLUMNS)
                .collect(),
            widths: BTreeMap::new(),
        }
    }
}

impl Layout {
    /// Every column once, and always the name, which holds the groups.
    fn repair(mut self) -> Self {
        let mut seen = Vec::new();
        for field in self.columns {
            if !seen.contains(&field) {
                seen.push(field);
            }
        }
        if !seen.contains(&Field::Name) {
            seen.insert(0, Field::Name);
        }
        self.columns = seen;
        self.widths
            .retain(|field, width| self.columns.contains(field) && (1..=MAX_WIDTH).contains(width));
        self
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Settings {
    version: Version,
    /// In seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scan_interval: Option<i32>,
    pub grouping: Grouping,
    /// The name of the layout in use.
    pub layout: String,
    pub layouts: Vec<Layout>,
    pub filters: Vec<SavedFilter>,
    pub rules: Vec<Rule>,
    /// Names of the user's own networks, as [`own_key`] writes them.
    pub own_networks: Vec<String>,
    pub thresholds: Thresholds,
    /// By name of the interface.
    pub antennas: BTreeMap<String, Antennas>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct Version(i64);

impl Default for Version {
    fn default() -> Self {
        Self(VERSION)
    }
}

impl Settings {
    /// The layout in use. The default one need not be stored.
    pub fn current_layout(&self) -> Layout {
        let stored = self.layouts.iter().find(|l| l.name == self.layout);
        stored.cloned().unwrap_or_default()
    }

    /// Replaces the layout with the same name, or adds it.
    pub fn set_layout(&mut self, layout: Layout) {
        match self.layouts.iter_mut().find(|l| l.name == layout.name) {
            Some(known) => *known = layout,
            None => self.layouts.push(layout),
        }
    }

    /// The default layout first, even if it was never changed.
    pub fn layout_names(&self) -> Vec<String> {
        let others = self.layouts.iter().map(|l| l.name.clone());
        [DEFAULT_LAYOUT.to_owned()]
            .into_iter()
            .chain(others.filter(|name| name != DEFAULT_LAYOUT))
            .collect()
    }

    /// Replaces the filter called `old`, or adds a new one.
    pub fn set_filter(&mut self, old: Option<&str>, new: SavedFilter) {
        let name = old.unwrap_or(&new.name);
        match self.filters.iter_mut().find(|f| f.name == name) {
            Some(known) => *known = new,
            None => self.filters.push(new),
        }
    }

    /// Reads as much as possible. The second value tells what was left out.
    fn parse(text: &str) -> (Self, Vec<String>) {
        let mut problems = Vec::new();
        let table = match text.parse::<toml::Table>() {
            Ok(table) => table,
            Err(error) => {
                problems.push(format!("not valid TOML: {}", error.message()));
                return (Self::default(), problems);
            }
        };
        let mut reader = Reader { table, problems };
        match reader
            .table
            .get("version")
            .and_then(toml::Value::as_integer)
        {
            Some(version) if version > VERSION => reader
                .problems
                .push("written by a newer version of Wavewalk".into()),
            Some(_) => {}
            None => reader.problems.push("version".into()),
        }

        let mut layouts: Vec<Layout> = Vec::new();
        for raw in reader.list::<RawLayout>("layouts") {
            let mut columns = Vec::new();
            for name in raw.columns {
                match toml::Value::String(name.clone()).try_into() {
                    Ok(field) => columns.push(field),
                    Err(_) => reader.problems.push(format!("column “{name}”")),
                }
            }
            let widths = raw.widths.into_iter().filter_map(|(name, width)| {
                Some((toml::Value::String(name).try_into().ok()?, width))
            });
            layouts.push(
                Layout {
                    name: raw.name,
                    columns,
                    widths: widths.collect(),
                }
                .repair(),
            );
        }
        let mut settings = Self {
            version: Version::default(),
            scan_interval: reader.value("scan_interval"),
            grouping: reader.value("grouping").unwrap_or_default(),
            layout: reader.value("layout").unwrap_or_default(),
            layouts,
            filters: reader.list("filters"),
            rules: reader.list("rules"),
            own_networks: reader.list("own_networks"),
            thresholds: reader.thresholds(),
            antennas: reader.map("antennas"),
        };
        let problems = &mut reader.problems;
        // Names must be usable to find things again.
        unique(&mut settings.layouts, |l| &l.name, problems);
        unique(&mut settings.filters, |f| &f.name, problems);
        unique(&mut settings.own_networks, |n| n, problems);
        settings.thresholds.repair();
        settings.antennas.values_mut().for_each(Antennas::repair);
        (settings, reader.problems)
    }
}

/// How the name of a network is stored. Bytes that are no text are escaped,
/// so two names never look the same. `None` if it hides its name.
pub fn own_key(row: &Row) -> Option<String> {
    let name = row.ssid.as_ref().filter(|_| row.has_name())?;
    Some(name.to_string())
}

#[derive(Deserialize)]
struct RawLayout {
    name: String,
    columns: Vec<String>,
    #[serde(default)]
    widths: BTreeMap<String, i32>,
}

fn unique<T>(items: &mut Vec<T>, name: fn(&T) -> &String, problems: &mut Vec<String>) {
    let mut seen: Vec<String> = Vec::new();
    items.retain(|item| {
        let name = name(item);
        let is_new = !name.trim().is_empty() && !seen.contains(name);
        if is_new {
            seen.push(name.clone());
        } else {
            problems.push(format!("second or empty name “{name}”"));
        }
        is_new
    });
}

/// Takes the file apart, so that one mistake costs only one entry.
struct Reader {
    table: toml::Table,
    problems: Vec<String>,
}

impl Reader {
    fn value<T: DeserializeOwned>(&mut self, key: &str) -> Option<T> {
        let value = self.table.remove(key)?;
        self.read(key, value)
    }

    fn read<T: DeserializeOwned>(&mut self, what: &str, value: toml::Value) -> Option<T> {
        match value.try_into() {
            Ok(value) => Some(value),
            Err(_) => {
                self.problems.push(what.to_owned());
                None
            }
        }
    }

    fn list<T: DeserializeOwned>(&mut self, key: &str) -> Vec<T> {
        let items = self.value::<Vec<toml::Value>>(key).unwrap_or_default();
        items
            .into_iter()
            .enumerate()
            .filter_map(|(i, item)| self.read(&format!("{key}, entry {}", i + 1), item))
            .collect()
    }

    fn thresholds(&mut self) -> Thresholds {
        let table = self.value("thresholds").unwrap_or_default();
        let mut inner = Self {
            table,
            problems: Vec::new(),
        };
        let mut thresholds = Thresholds::default();
        if let Some(value) = inner.value("low_snr_db") {
            thresholds.low_snr_db = value;
        }
        if let Some(value) = inner.value("high_use_percent") {
            thresholds.high_use_percent = value;
        }
        if let Some(value) = inner.value("narrow_below_mhz") {
            thresholds.narrow_below_mhz = value;
        }
        if let Some(value) = inner.value("channels_2ghz") {
            thresholds.channels_2ghz = value;
        }
        let problems = inner.problems.into_iter();
        self.problems
            .extend(problems.map(|p| format!("thresholds, {p}")));
        thresholds
    }

    fn map<T: DeserializeOwned>(&mut self, key: &str) -> BTreeMap<String, T> {
        let items = self.value::<toml::Table>(key).unwrap_or_default();
        items
            .into_iter()
            .filter_map(|(name, item)| {
                let item = self.read(&format!("{key}, “{name}”"), item)?;
                Some((name, item))
            })
            .collect()
    }
}

type Listener = Box<dyn Fn(&str)>;

/// The settings in memory and on disk.
pub struct Store {
    path: PathBuf,
    settings: RefCell<Settings>,
    /// To tell the user when something could not be read or saved.
    listeners: RefCell<Vec<Listener>>,
    /// What happened before anyone listened.
    first_problem: RefCell<Option<String>>,
}

impl Store {
    pub fn open(path: PathBuf) -> Self {
        let (settings, problem) = match read(&path) {
            Ok(Found { settings, copy, .. }) => (settings, copy.map(|c| c.to_string())),
            Err(error) => (
                Settings::default(),
                Some(format!("The settings could not be read: {error}")),
            ),
        };
        Self {
            path,
            settings: RefCell::new(settings),
            listeners: RefCell::default(),
            first_problem: RefCell::new(problem),
        }
    }

    /// Do not hold this while calling [`Self::change`].
    pub fn get(&self) -> Ref<'_, Settings> {
        self.settings.borrow()
    }

    pub fn listen(&self, listener: impl Fn(&str) + 'static) {
        if let Some(problem) = self.first_problem.take() {
            listener(&problem);
        }
        self.listeners.borrow_mut().push(Box::new(listener));
    }

    /// Changes the settings and saves them. Another window may have saved in
    /// the meantime, so the change is applied to what the file holds now. It
    /// should therefore touch only what is meant to change.
    pub fn change(&self, change: impl Fn(&mut Settings)) {
        change(&mut self.settings.borrow_mut());
        let result = read(&self.path).and_then(|mut found| {
            change(&mut found.settings);
            if !found.exists || found.copy.is_some() || found.settings != found.before {
                write(&self.path, &found.settings)?;
            }
            Ok(())
        });
        if let Err(error) = result {
            let text = format!("The settings could not be saved: {error}");
            for listener in self.listeners.borrow().iter() {
                listener(&text);
            }
        }
    }
}

struct Found {
    settings: Settings,
    before: Settings,
    exists: bool,
    /// Set if something was left out.
    copy: Option<Copy>,
}

struct Copy {
    path: PathBuf,
    problems: Vec<String>,
}

impl std::fmt::Display for Copy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        const SHOWN: usize = 3;
        let shown: Vec<_> = self.problems.iter().take(SHOWN).cloned().collect();
        let more = match self.problems.len().saturating_sub(SHOWN) {
            0 => String::new(),
            n => format!(" and {n} more"),
        };
        write!(
            f,
            "Some settings could not be read and are not used: {}{more}. The file was copied to {}.",
            shown.join("; "),
            self.path.display()
        )
    }
}

/// A missing file is fine. An error means that the file must not be written.
fn read(path: &Path) -> io::Result<Found> {
    let bytes = match fs::metadata(path) {
        Ok(about) if about.len() > MAX_FILE_SIZE => {
            return Err(io::Error::other("the file is too large"));
        }
        Ok(_) => fs::read(path)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(Found {
                settings: Settings::default(),
                before: Settings::default(),
                exists: false,
                copy: None,
            });
        }
        Err(error) => return Err(error),
    };
    let (settings, problems) = match str::from_utf8(&bytes) {
        Ok(text) => Settings::parse(text),
        Err(_) => (Settings::default(), vec!["not valid UTF-8".into()]),
    };
    let copy = if problems.is_empty() {
        None
    } else {
        Some(Copy {
            path: keep_copy(path, &bytes)?,
            problems,
        })
    };
    Ok(Found {
        before: settings.clone(),
        settings,
        exists: true,
        copy,
    })
}

/// Copies a file that could not be read completely, once for each content.
fn keep_copy(path: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    for number in 1..1000 {
        let copy = path.with_file_name(format!("settings-damaged-{number}.toml"));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&copy)
        {
            Ok(mut file) => {
                file.write_all(bytes)?;
                return Ok(copy);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                if fs::read(&copy).is_ok_and(|known| known == bytes) {
                    return Ok(copy);
                }
            }
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::other("too many damaged copies"))
}

/// Replaces the file in one step, so that it is never half written.
fn write(path: &Path, settings: &Settings) -> io::Result<()> {
    let text = toml::to_string(settings).map_err(io::Error::other)?;
    // The file may be a link into a folder with configuration files.
    let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let new = path.with_extension(format!("{}.new", std::process::id()));
    let result = fs::File::create(&new)
        .and_then(|mut file| {
            file.write_all(text.as_bytes())?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&new, &path));
    if result.is_err() {
        // It may not even exist.
        let _ = fs::remove_file(&new);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::antenna::Profile;
    use std::rc::Rc;
    use wavewalk_core::{Condition, Match, Operand, Operator};

    fn busy() -> Filter {
        let condition = Condition::new(
            Field::ChannelUse,
            Operator::Above,
            Some(Operand::Number(30.0)),
        );
        Filter::Group {
            mode: Match::All,
            conditions: vec![Filter::Condition(condition.unwrap())],
        }
    }

    fn full() -> Settings {
        Settings {
            version: Version::default(),
            scan_interval: Some(30),
            grouping: Grouping::AccessPoint,
            layout: "Mine".into(),
            layouts: vec![Layout {
                name: "Mine".into(),
                columns: vec![Field::Signal, Field::Name, Field::RoamingK],
                widths: [(Field::Signal, 120)].into(),
            }],
            filters: vec![SavedFilter {
                name: "Busy, \"30 %\" 📡".into(),
                filter: busy(),
            }],
            rules: vec![Rule {
                name: "Busy".into(),
                color: RuleColor::Orange,
                filter: busy(),
            }],
            own_networks: vec!["Home".into(), "<b>\\xff".into()],
            thresholds: Thresholds {
                low_snr_db: 25.0,
                high_use_percent: 40.0,
                narrow_below_mhz: 40,
                channels_2ghz: vec![1, 5, 9, 13],
            },
            antennas: [(
                "wlan-test".into(),
                Antennas::with(Profile {
                    name: "Roof".into(),
                    kind: "Directional".into(),
                    notes: String::new(),
                    offset_db: 2.5,
                }),
            )]
            .into(),
        }
    }

    fn folder() -> (tempfile::TempDir, PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        // The folder of the program does not exist at first.
        let path = folder.path().join("wavewalk/settings.toml");
        (folder, path)
    }

    fn problems_of(store: &Store) -> Vec<String> {
        let heard = Rc::new(RefCell::new(Vec::new()));
        store.listen({
            let heard = heard.clone();
            move |text| heard.borrow_mut().push(text.to_owned())
        });
        heard.take()
    }

    #[test]
    fn everything_survives_a_restart() {
        let (_folder, path) = folder();
        let store = Store::open(path.clone());
        assert_eq!(*store.get(), Settings::default());
        assert!(!path.exists(), "nothing is written without a change");
        store.change(|s| *s = full());
        let store = Store::open(path.clone());
        assert_eq!(*store.get(), full());
        assert_eq!(problems_of(&store), Vec::<String>::new());
        let files = fs::read_dir(path.parent().unwrap()).unwrap().count();
        assert_eq!(files, 1, "no leftovers");
    }

    #[test]
    fn one_mistake_costs_one_entry() {
        let text = r#"
            version = 1
            scan_interval = "often"
            grouping = "vendor"
            layout = "Mine"
            unknown = 7
            own_networks = ["Home", 3, "Home"]
            [[layouts]]
            name = "Mine"
            columns = ["signal", "smell", "signal"]
            widths = { signal = 90, smell = 4, channel = 9, name = -5 }
            [[filters]]
            name = "Bad"
            filter = { field = "smell", operator = "is", value = 1 }
            [[filters]]
            name = "Good"
            filter = { field = "name", operator = "contains", value = "x" }
            [[filters]]
            name = "Good"
            filter = { field = "name", operator = "contains", value = "y" }
            [[rules]]
            name = "No color"
            filter = { field = "name", operator = "contains", value = "x" }
            [thresholds]
            low_snr_db = "loud"
            high_use_percent = 700.0
            channels_2ghz = [1, 99]
            [antennas.a]
            active = 7
            profiles = []
            [antennas.b]
            profiles = "none"
        "#;
        let (settings, problems) = Settings::parse(text);
        assert_eq!(settings.scan_interval, None);
        assert_eq!(settings.grouping, Grouping::Vendor);
        let layout = settings.current_layout();
        assert_eq!(layout.columns, [Field::Name, Field::Signal]);
        assert_eq!(layout.widths, [(Field::Signal, 90)].into());
        let names: Vec<_> = settings.filters.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Good"]);
        assert_eq!(settings.rules, []);
        assert_eq!(settings.antennas.len(), 1);
        assert_eq!(settings.antennas["a"].offset_db(), 0.0);
        assert_eq!(settings.own_networks, ["Home"]);
        let expected = Thresholds {
            high_use_percent: 100.0,
            channels_2ghz: vec![1],
            ..Thresholds::default()
        };
        assert_eq!(settings.thresholds, expected);
        assert_eq!(problems.len(), 9, "{problems:?}");
    }

    #[test]
    fn older_files_lack_things() {
        let (settings, problems) = Settings::parse("version = 1\ngrouping = \"name\"");
        assert_eq!(settings.grouping, Grouping::Name);
        assert_eq!(settings.current_layout(), Layout::default());
        assert_eq!(problems, Vec::<String>::new());
    }

    #[test]
    fn damaged_files_are_kept() {
        for content in [
            &b"version = 1\nfilters = [["[..],
            b"\xff\xfe\x00",
            b"version = 2\ngrouping = \"name\"",
            b"",
        ] {
            let (_folder, path) = folder();
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, content).unwrap();
            let store = Store::open(path.clone());
            assert_eq!(problems_of(&store).len(), 1);
            assert_eq!(fs::read(&path).unwrap(), content, "not touched yet");
            // Opening it again must not fill the folder.
            Store::open(path.clone());
            store.change(|s| s.scan_interval = Some(60));
            let copy = path.with_file_name("settings-damaged-1.toml");
            assert_eq!(fs::read(copy).unwrap(), content);
            assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 2);
            let store = Store::open(path);
            assert_eq!(store.get().scan_interval, Some(60));
            assert!(problems_of(&store).is_empty());
        }
    }

    #[test]
    fn two_windows_do_not_undo_each_other() {
        let (_folder, path) = folder();
        let (a, b) = (Store::open(path.clone()), Store::open(path.clone()));
        a.change(|s| s.grouping = Grouping::Name);
        b.change(|s| s.scan_interval = Some(5));
        let both = Store::open(path);
        assert_eq!(both.get().grouping, Grouping::Name);
        assert_eq!(both.get().scan_interval, Some(5));
    }

    #[test]
    fn a_failed_save_is_reported_and_the_change_still_works() {
        let (_folder, path) = folder();
        // A file is where the folder should be.
        fs::write(path.parent().unwrap(), "x").unwrap();
        let store = Store::open(path);
        let heard = Rc::new(RefCell::new(0));
        store.listen({
            let heard = heard.clone();
            move |_| *heard.borrow_mut() += 1
        });
        let before = *heard.borrow();
        store.change(|s| s.grouping = Grouping::Name);
        assert_eq!(*heard.borrow(), before + 1);
        assert_eq!(store.get().grouping, Grouping::Name);
    }

    #[test]
    fn links_stay_links() {
        let (folder, path) = folder();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let real = folder.path().join("real.toml");
        fs::write(&real, "version = 1").unwrap();
        std::os::unix::fs::symlink(&real, &path).unwrap();
        Store::open(path.clone()).change(|s| s.scan_interval = Some(5));
        assert!(path.is_symlink());
        assert!(fs::read_to_string(real).unwrap().contains("scan_interval"));
    }

    #[test]
    fn layouts_and_filters_are_found_by_name() {
        let mut settings = Settings::default();
        assert_eq!(settings.layout_names(), [DEFAULT_LAYOUT]);
        let mine = full().layouts.remove(0);
        settings.set_layout(mine.clone());
        settings.set_layout(mine);
        assert_eq!(settings.layout_names(), [DEFAULT_LAYOUT, "Mine"]);
        settings.layout = "Gone".into();
        assert_eq!(settings.current_layout(), Layout::default());

        let named = |name: &str| SavedFilter {
            name: name.into(),
            filter: busy(),
        };
        settings.set_filter(None, named("a"));
        settings.set_filter(None, named("b"));
        settings.set_filter(Some("a"), named("c"));
        let names: Vec<_> = settings.filters.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["c", "b"]);
    }
}
