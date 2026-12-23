//! The film stock database: `data/stocks.toml` built in, plus the user's own `stocks.toml` (same
//! form) that adds stocks or replaces built-in ones by name. A stock suggests the film type and
//! engine a roll of it develops with.

use std::path::Path;
use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};

use crate::develop::{self, Adjustments, EngineKind, Film};
use crate::dx::DxProduct;
use crate::settings::ImageSetting;
use crate::{Error, Result};

const BUILT_IN: &str = include_str!("../data/stocks.toml");

/// File name of the user's stocks in the config folder.
pub const USER_FILE: &str = "stocks.toml";
/// DX numbers the user assigned to stocks (next to [`USER_FILE`]), written by the app:
/// `[code]` then `"95-14" = "Kodak Portra 160"`.
pub const DX_FILE: &str = "dx-codes.toml";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StockType {
    ColorNegative,
    Slide,
    BwNegative,
    BwPositive,
}

impl StockType {
    pub fn label(self) -> &'static str {
        match self {
            StockType::ColorNegative => "Color negative",
            StockType::Slide => "Slide",
            StockType::BwNegative => "B&W negative",
            StockType::BwPositive => "B&W positive",
        }
    }

    pub fn film(self) -> Film {
        match self {
            StockType::ColorNegative => Film::ColorNegative,
            StockType::Slide => Film::Positive,
            StockType::BwNegative => Film::BwNegative,
            StockType::BwPositive => Film::BwPositive,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stock {
    pub name: String,
    pub maker: String,
    #[serde(rename = "type")]
    pub kind: StockType,
    pub iso: u32,
    pub process: String,
    #[serde(default)]
    pub formats: Vec<String>,
    #[serde(default)]
    pub aliases: Vec<String>,
    /// Abbreviation for file names ("P400").
    #[serde(default)]
    pub short: String,
    #[serde(default)]
    pub discontinued: bool,
    /// Read as `engine = "print"` (lowercase) from stocks.toml; Print when not given.
    #[serde(default = "print_engine")]
    pub engine: EngineKind,
    /// Print engine contrast to start from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contrast: Option<f32>,
    /// The setup new pictures of it start from, by name ([`crate::setups::SetupStore::find`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<String>,
    /// DX numbers on the film's edge code ("115-10", or "115" for any generation), from the
    /// registry or confirmed on film.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dx: Vec<DxProduct>,
    /// DX numbers from community lists only, not confirmed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dx_unverified: Vec<DxProduct>,
}

fn print_engine() -> EngineKind {
    EngineKind::Print
}

impl Stock {
    /// The film type a roll of this stock is scanned as.
    pub fn film(&self) -> Film {
        self.kind.film()
    }

    /// The engine suggested for it; positives only develop with the classic engine.
    pub fn engine(&self) -> EngineKind {
        if self.film().is_positive() {
            return EngineKind::Classic;
        }
        self.engine
    }

    /// Puts the stock's Print contrast on a setting that develops with the Print engine. False
    /// when nothing changed.
    pub fn apply_contrast(&self, s: &mut ImageSetting) -> bool {
        let Some(c) = self.contrast else {
            return false;
        };
        match develop::adjustments(s) {
            Adjustments::Negative {
                exposure,
                balance,
                print_contrast: Some(old),
            } if (old - c).abs() > f32::EPSILON => {
                develop::set_adjustments(
                    s,
                    &Adjustments::Negative {
                        exposure,
                        balance,
                        print_contrast: Some(c),
                    },
                );
                true
            }
            _ => false,
        }
    }

    /// Every normalized name the stock answers to: its name with and without the maker, its
    /// abbreviation and its aliases.
    fn keys(&self) -> impl Iterator<Item = String> + '_ {
        let name = normalize(&self.name);
        let bare = name
            .strip_prefix(&normalize(&self.maker))
            .filter(|b| !b.is_empty())
            .map(str::to_string);
        std::iter::once(name).chain(bare).chain(
            std::iter::once(self.short.as_str())
                .chain(self.aliases.iter().map(String::as_str))
                .filter(|s| !s.is_empty())
                .map(normalize),
        )
    }
}

#[derive(Deserialize)]
struct StockFile {
    #[serde(default)]
    stock: Vec<Stock>,
}

/// Lowercase letters, digits and `+` only, so "Tri-X 400", "trix400" and "TRI X 400" match.
pub fn normalize(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric() || *c == '+')
        .flat_map(char::to_lowercase)
        .collect()
}

#[derive(Clone, Debug, Default)]
pub struct StockDb {
    pub stocks: Vec<Stock>,
    /// DX numbers the user assigned, with the stock name; they win over the stocks' own.
    pub learned: Vec<(DxProduct, String)>,
}

#[derive(Default, Serialize, Deserialize)]
struct DxFile {
    #[serde(default)]
    code: std::collections::BTreeMap<String, String>,
}

fn read_dx_file(path: &Path) -> Result<DxFile> {
    if !path.is_file() {
        return Ok(DxFile::default());
    }
    let text = std::fs::read_to_string(path)?;
    toml::from_str(&text).map_err(|e| Error::Format(format!("{}: {e}", path.display())))
}

/// Records that the DX number `code` means the stock named `stock`, in the user's DX file.
pub fn remember_dx(path: &Path, code: DxProduct, stock: &str) -> Result<()> {
    let mut f = read_dx_file(path)?;
    f.code.insert(code.to_string(), stock.to_string());
    let text = toml::to_string(&f).map_err(|e| Error::Format(format!("DX codes: {e}")))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, text)?;
    Ok(())
}

impl StockDb {
    /// The stocks that ship with Flexdrum.
    pub fn built_in() -> StockDb {
        StockDb {
            stocks: parse(BUILT_IN).expect("data/stocks.toml parses"),
            learned: Vec::new(),
        }
    }

    /// The built-in stocks with the user's file (when it exists) laid over them. A user file
    /// that does not parse is reported and left out.
    pub fn load(user: Option<&Path>) -> (StockDb, Option<String>) {
        let mut db = StockDb::built_in();
        let mut dx_err = None;
        if let Some(dx) = user.map(|p| p.with_file_name(DX_FILE)) {
            match read_dx_file(&dx) {
                Ok(f) => {
                    db.learned = f
                        .code
                        .into_iter()
                        .filter_map(|(k, v)| Some((k.parse().ok()?, v)))
                        .collect();
                }
                Err(e) => dx_err = Some(e.to_string()),
            }
        }
        let Some(path) = user.filter(|p| p.is_file()) else {
            return (db, dx_err);
        };
        let read = std::fs::read_to_string(path)
            .map_err(Error::from)
            .and_then(|t| parse(&t));
        match read {
            Ok(mine) => {
                db.merge(mine);
                (db, dx_err)
            }
            Err(e) => (db, Some(format!("{}: {e}", path.display()))),
        }
    }

    /// Adds stocks, replacing any with the same name.
    pub fn merge(&mut self, stocks: Vec<Stock>) {
        for s in stocks {
            let key = normalize(&s.name);
            match self.stocks.iter_mut().find(|t| normalize(&t.name) == key) {
                Some(t) => *t = s,
                None => self.stocks.push(s),
            }
        }
    }

    /// The stock a typed name means: its full name, abbreviation or an alias, ignoring case,
    /// spaces and punctuation, with or without the maker in front.
    pub fn find(&self, name: &str) -> Option<&Stock> {
        let q = normalize(name);
        if q.is_empty() {
            return None;
        }
        let hit = |q: &str| self.stocks.iter().find(|s| s.keys().any(|k| k == q));
        hit(&q).or_else(|| {
            self.stocks.iter().find(|s| {
                let maker = normalize(&s.maker);
                q.strip_prefix(&maker)
                    .is_some_and(|rest| !rest.is_empty() && s.keys().any(|k| k == rest))
            })
        })
    }

    /// The stock a decoded DX product names, and whether that number is confirmed (the
    /// user's own, the registry's or read on film). An exact number (part 1 and 2) wins over a
    /// stock that lists part 1 for any generation.
    pub fn find_dx(&self, code: DxProduct) -> Option<(&Stock, bool)> {
        if let Some((_, name)) = self.learned.iter().find(|(d, _)| d.matches(code)) {
            return self.find(name).map(|s| (s, true));
        }
        let with = |exact: bool, verified: bool| {
            self.stocks.iter().find(|s| {
                let list = if verified { &s.dx } else { &s.dx_unverified };
                list.iter()
                    .any(|d| d.matches(code) && d.part2.is_some() == exact)
            })
        };
        [(true, true), (true, false), (false, true), (false, false)]
            .into_iter()
            .find_map(|(exact, verified)| with(exact, verified).map(|s| (s, verified)))
    }

    /// Stocks whose name, maker or alias contains `text` (case and punctuation ignored), current
    /// stocks first.
    pub fn search(&self, text: &str) -> Vec<&Stock> {
        let q = normalize(text);
        let mut out: Vec<&Stock> = self
            .stocks
            .iter()
            .filter(|s| {
                q.is_empty()
                    || s.keys().any(|k| k.contains(&q))
                    || normalize(&format!("{} {}", s.maker, s.name)).contains(&q)
            })
            .collect();
        out.sort_by_key(|s| s.discontinued);
        out
    }
}

static SHARED: RwLock<Option<Arc<StockDb>>> = RwLock::new(None);

/// The stock database exports resolve names with: the built-in stocks, plus the user's file once
/// [`use_user_file`] has been called.
pub fn shared() -> Arc<StockDb> {
    if let Some(db) = SHARED.read().ok().and_then(|g| g.clone()) {
        return db;
    }
    let db = Arc::new(StockDb::built_in());
    if let Ok(mut g) = SHARED.write() {
        g.get_or_insert_with(|| db.clone());
    }
    db
}

/// (Re)loads the shared database with the user's stocks file laid over the built-in list.
/// Returns a message when that file does not parse.
pub fn use_user_file(path: Option<&Path>) -> Option<String> {
    let (db, err) = StockDb::load(path);
    if let Ok(mut g) = SHARED.write() {
        *g = Some(Arc::new(db));
    }
    err
}

fn parse(text: &str) -> Result<Vec<Stock>> {
    toml::from_str::<StockFile>(text)
        .map(|f| f.stock)
        .map_err(|e| Error::Format(format!("stocks: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_list_parses_and_names_are_unique() {
        let db = StockDb::built_in();
        assert!(db.stocks.len() >= 50, "{}", db.stocks.len());
        let mut keys: Vec<String> = db.stocks.iter().map(|s| normalize(&s.name)).collect();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), db.stocks.len());
        for s in &db.stocks {
            assert!(
                s.iso > 0 && !s.short.is_empty() && !s.process.is_empty(),
                "{s:?}"
            );
            assert!(s.name.starts_with(&s.maker) || s.name.starts_with("Fomapan"));
        }
    }

    #[test]
    fn every_alias_finds_one_stock_only() {
        let db = StockDb::built_in();
        for s in &db.stocks {
            for k in s.keys() {
                let owners: Vec<_> = db
                    .stocks
                    .iter()
                    .filter(|t| t.keys().any(|tk| tk == k))
                    .map(|t| &t.name)
                    .collect();
                assert_eq!(owners.len(), 1, "{k} is claimed by {owners:?}");
            }
        }
    }

    #[test]
    fn lookup_by_alias_maker_and_spelling() {
        let db = StockDb::built_in();
        let name = |q: &str| db.find(q).map(|s| s.name.as_str());
        assert_eq!(name("Portra 400"), Some("Kodak Portra 400"));
        assert_eq!(name("kp400"), Some("Kodak Portra 400"));
        assert_eq!(name("Kodak Tri-X"), Some("Kodak Tri-X 400"));
        assert_eq!(name("TRI X"), Some("Kodak Tri-X 400"));
        assert_eq!(name("hp5+"), Some("Ilford HP5 Plus"));
        assert_eq!(name("Ilford HP5"), Some("Ilford HP5 Plus"));
        assert_eq!(name("RVP 50"), Some("Fujifilm Velvia 50"));
        assert_eq!(name("nothing like it"), None);
        assert_eq!(name(""), None);
    }

    #[test]
    fn stocks_suggest_film_and_engine() {
        let db = StockDb::built_in();
        let s = db.find("Velvia 50").unwrap();
        assert_eq!(
            (s.film(), s.engine()),
            (Film::Positive, EngineKind::Classic)
        );
        let s = db.find("HP5").unwrap();
        assert_eq!(
            (s.film(), s.engine()),
            (Film::BwNegative, EngineKind::Print)
        );
        let s = db.find("Portra 400").unwrap();
        assert_eq!(
            (s.film(), s.engine()),
            (Film::ColorNegative, EngineKind::Print)
        );
        assert_eq!(s.contrast, Some(0.95));
        assert!(db.find("C200").unwrap().discontinued);
    }

    #[test]
    fn user_file_adds_and_replaces_stocks() {
        let dir = std::env::temp_dir().join(format!("fd-stocks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(USER_FILE);
        std::fs::write(
            &path,
            r#"
[[stock]]
name = "Kodak Portra 400"
maker = "Kodak"
type = "color-negative"
iso = 400
process = "C-41"
short = "PORTRA"
engine = "flat"

[[stock]]
name = "Home Brew 50"
maker = "Me"
type = "bw-negative"
iso = 50
process = "B&W"
aliases = ["HB50"]
"#,
        )
        .unwrap();
        let (db, err) = StockDb::load(Some(&path));
        assert!(err.is_none(), "{err:?}");
        assert_eq!(db.stocks.len(), StockDb::built_in().stocks.len() + 1);
        let p = db.find("Portra 400").unwrap();
        assert_eq!((p.short.as_str(), p.engine()), ("PORTRA", EngineKind::Flat));
        assert_eq!(db.find("hb50").unwrap().iso, 50);
        std::fs::write(&path, "[[stock]]\nname = 3").unwrap();
        let (db, err) = StockDb::load(Some(&path));
        assert!(err.is_some());
        assert_eq!(db.stocks.len(), StockDb::built_in().stocks.len());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn dx_numbers_find_one_stock_each() {
        let db = StockDb::built_in();
        let mut seen: Vec<(DxProduct, &str)> = Vec::new();
        for s in &db.stocks {
            for d in s.dx.iter().chain(&s.dx_unverified) {
                assert!(d.part2.is_some(), "{}: {d}", s.name);
                if let Some(other) = seen.iter().find(|x| x.0 == *d) {
                    panic!("{d} is claimed by {} and {}", other.1, s.name);
                }
                seen.push((*d, &s.name));
            }
        }
        assert!(seen.len() >= 25, "{}", seen.len());
        let name = |p: &str| {
            db.find_dx(p.parse().unwrap())
                .map(|(s, v)| (s.name.as_str(), v))
        };
        assert_eq!(name("64-5"), Some(("Kodak Tri-X 400", true)));
        assert_eq!(name("109-9"), Some(("Ilford HP5 Plus", true)));
        assert_eq!(name("83-5"), Some(("Kodak Gold 200", true)));
        assert_eq!(name("95-13"), Some(("Kodak Portra 400", false)));
        assert_eq!(name("1-1"), None);
    }

    #[test]
    fn learned_dx_numbers_win_and_persist() {
        let dir = std::env::temp_dir().join(format!("fd-dx-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let stocks = dir.join(USER_FILE);
        let code: DxProduct = "95-13".parse().unwrap();
        remember_dx(&dir.join(DX_FILE), code, "Kodak Gold 200").unwrap();
        remember_dx(
            &dir.join(DX_FILE),
            "7-7".parse().unwrap(),
            "Ilford HP5 Plus",
        )
        .unwrap();
        let (db, err) = StockDb::load(Some(&stocks));
        assert!(err.is_none(), "{err:?}");
        assert_eq!(db.learned.len(), 2);
        assert_eq!(
            db.find_dx(code).map(|(s, v)| (s.name.as_str(), v)),
            Some(("Kodak Gold 200", true))
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn search_lists_current_stocks_first() {
        let db = StockDb::built_in();
        let hits = db.search("portra");
        assert!(hits.len() >= 4);
        assert!(!hits[0].discontinued);
        assert!(hits.last().unwrap().discontinued);
        assert_eq!(db.search("").len(), db.stocks.len());
    }

    /// stocks.toml names engines in lowercase; a stock without one suggests Print.
    #[test]
    fn stocks_toml_reads_lowercase_engines() {
        let stock = |engine: &str| {
            let text = format!(
                "name = \"X\"\nmaker = \"Y\"\ntype = \"color-negative\"\niso = 100\nprocess = \"C-41\"\n{engine}"
            );
            toml::from_str::<Stock>(&text).unwrap().engine
        };
        assert_eq!(stock("engine = \"classic\""), EngineKind::Classic);
        assert_eq!(stock("engine = \"print\""), EngineKind::Print);
        assert_eq!(stock("engine = \"flat\""), EngineKind::Flat);
        assert_eq!(stock(""), EngineKind::Print);
    }
}
