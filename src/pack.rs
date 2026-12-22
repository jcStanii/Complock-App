use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub const BUNDLED: &str = include_str!("../assets/pack-data.json");
pub const SITE: &str = "https://deadlockconfig.com";
pub type Values = BTreeMap<String, String>;

#[derive(Deserialize, Debug)]
pub struct Pack {
    #[serde(skip)]
    pub digest: String,
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    app_min: u32,
    pub base: Vec<Item>,
    pub option: Vec<Item>,
    pub group: Vec<Group>,
    pub files: BTreeMap<String, Pak>,
    pub gameinfo: String,
    est_scale: Option<Scale>,
}

#[derive(Deserialize, Debug)]
struct Scale {
    n: f64,
    avg: f64,
    low: f64,
}

#[derive(Deserialize, Debug)]
pub struct Group {
    pub id: String,
    pub title: String,
}

#[derive(Default, Deserialize, Debug)]
#[serde(default)]
pub struct Item {
    pub id: String,
    pub title: String,
    pub text: String,
    pub how: String,
    pub by: String,
    pub warn: String,
    pub group: String,
    pub toggles: String,
    pub toggles_label: String,
    pub avg: String,
    pub low: String,
    est_avg: Option<String>,
    est_low: Option<String>,
    pub updated: Option<Update>,
    pub choice: Vec<Item>,
    pub choice_label: String,
    pub fov: Option<Fov>,
    on: bool,
    default: bool,
    flag: Option<String>,
    pub included: Option<String>,
    pak: Option<String>,
    paks: Vec<String>,
    variants: Values,
    gameinfo: Values,
    gameinfo_off: Values,
    gameinfo_else: Option<Values>,
}

#[derive(Deserialize, Debug)]
pub struct Update {
    pub text: String,
    #[serde(default)]
    pub new: bool,
    #[serde(default)]
    pub href: String,
}

#[derive(Deserialize, Debug)]
pub struct Fov {
    pub default: String,
    pub cvar: String,
    from: f64,
    to: f64,
    by: f64,
}

impl Fov {
    pub fn values(&self) -> Vec<String> {
        let mut v = vec!["0".into()];
        for i in 0..=500 {
            let x = self.from + (i as f64) * self.by;
            if x > self.to + 1e-9 {
                break;
            }
            v.push(format!("{x:.2}"));
        }
        v
    }
}

#[derive(Deserialize, Debug)]
pub struct Pak {
    pub num: u8,
    pub title: String,
    pub parts: Vec<Part>,
}

#[derive(Deserialize, Debug)]
pub struct Part {
    pub name: String,
    pub size: u64,
    pub csize: u64,
    pub crc: u32,
    pub sha256: String,
    pub url: Urls,
}

#[derive(Deserialize, Debug)]
#[serde(untagged)]
pub enum Urls {
    Single(String),
    Split(Vec<String>),
}

impl Part {
    pub fn urls(&self) -> &[String] {
        match &self.url {
            Urls::Single(s) => std::slice::from_ref(s),
            Urls::Split(v) => v,
        }
    }
}

pub fn safe_name(name: &str) -> bool {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^pak[0-9]{2}_(dir|[0-9]{3})\.vpk$").unwrap()
    });
    RE.is_match(name)
}

pub fn safe_path(path: &str) -> bool {
    path.starts_with('/')
        && !path.starts_with("//")
        && !path.contains(['\\', '%'])
        && !path.contains("..")
        && !path.chars().any(|c| c.is_whitespace() || c.is_control())
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Selection {
    pub enabled: BTreeSet<String>,
    pub choices: Values,
    pub fov: Option<String>,
    pub video: bool,
}

impl Selection {
    pub fn included(&self, item: &Item) -> bool {
        item.included
            .as_ref()
            .is_some_and(|id| self.enabled.contains(id))
    }
    pub fn chosen<'a>(&self, item: &'a Item) -> Option<&'a Item> {
        self.choices
            .get(&item.id)
            .and_then(|id| item.choice.iter().find(|c| c.id == *id))
            .or_else(|| item.default_choice())
    }
    pub fn toggle(&mut self, item: &Item) {
        if item.id == "video" {
            self.video = !self.video;
        } else if !self.enabled.remove(&item.id) {
            self.enabled.insert(item.id.clone());
        }
    }
}

impl Item {
    pub fn video() -> Self {
        Self {
            id: "video".into(),
            title: crate::config::VIDEO_TITLE.into(),
            text: crate::config::VIDEO_TEXT.into(),
            ..Default::default()
        }
    }
    fn default_choice(&self) -> Option<&Item> {
        self.choice
            .iter()
            .find(|c| c.default)
            .or(self.choice.first())
    }
    pub fn stats(&self) -> bool {
        !self.avg.is_empty() || !self.low.is_empty()
    }
    fn factors(&self) -> [f64; 2] {
        fn factor(s: &str) -> f64 {
            1. + s
                .trim_end_matches('%')
                .replace('−', "-")
                .parse::<f64>()
                .unwrap_or(0.)
                / 100.
        }
        [
            factor(self.est_avg.as_deref().unwrap_or(&self.avg)),
            factor(self.est_low.as_deref().unwrap_or(&self.low)),
        ]
    }
}

#[derive(Default)]
pub struct Resolved<'a> {
    pub paks: BTreeMap<u8, (&'a str, &'a str, &'a Pak)>,
    pub lines: Values,
    pub off: Values,
}

fn valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c))
}

impl Pack {
    pub fn parse(text: &str) -> Result<Self> {
        let mut pack: Pack = serde_json::from_str(text.trim_start_matches('\u{feff}'))
            .context("Invalid pack JSON")?;
        pack.digest = format!("{:x}", Sha256::digest(text.as_bytes()));
        ensure!(pack.app_min <= 4, "This pack needs a newer updater");
        ensure!(
            !pack.base.is_empty() && !pack.files.is_empty(),
            "Empty pack"
        );
        let mut groups = BTreeSet::new();
        for group in &pack.group {
            ensure!(
                valid_id(&group.id) && groups.insert(group.id.as_str()),
                "Invalid or duplicate group"
            );
        }
        let mut parents = BTreeMap::new();
        for item in &pack.option {
            ensure!(
                groups.contains(item.group.as_str()),
                "Unknown group for {}",
                item.id
            );
        }
        let mut ids = BTreeSet::new();
        for item in pack.base.iter().chain(&pack.option) {
            ensure!(
                valid_id(&item.id)
                    && ids.insert(&item.id)
                    && !matches!(item.id.as_str(), "video" | "fov" | "none" | "all"),
                "Bad or repeated item ID"
            );
            if !item.toggles.is_empty() {
                ensure!(
                    groups.contains(item.toggles.as_str())
                        && parents
                            .insert(item.toggles.as_str(), item.group.as_str())
                            .is_none(),
                    "Unknown or repeated toggle group on {}",
                    item.id
                );
            }
            if let Some(included) = &item.included {
                ensure!(
                    included != &item.id && pack.option.iter().any(|o| &o.id == included),
                    "Unknown or recursive inclusion on {}",
                    item.id
                );
            }
            let mut choices = BTreeSet::new();
            for c in &item.choice {
                ensure!(
                    choices.insert(&c.id)
                        && !matches!(c.id.as_str(), "off" | "false")
                        && c.choice.is_empty()
                        && c.toggles.is_empty(),
                    "Invalid or duplicate choice for {}",
                    item.id
                );
            }
            ensure!(
                item.choice.iter().filter(|c| c.default).count() <= 1,
                "Multiple default choices on {}",
                item.id
            );
            if let Some(f) = &item.fov {
                ensure!(
                    valid_id(&f.cvar)
                        && f.by > 0.
                        && f.to >= f.from
                        && (f.to - f.from) / f.by <= 500.
                        && f.values().contains(&f.default),
                    "Invalid FOV range"
                );
            }
            for x in std::iter::once(item).chain(&item.choice) {
                ensure!(valid_id(&x.id), "Invalid choice");
                for name in x.pak.iter().chain(&x.paks).chain(x.variants.values()) {
                    ensure!(pack.files.contains_key(name), "Unknown file {name}");
                }
                for (k, v) in x
                    .gameinfo
                    .iter()
                    .chain(&x.gameinfo_off)
                    .chain(x.gameinfo_else.iter().flatten())
                {
                    ensure!(
                        valid_id(k) && !v.contains(['"', '\n', '\r', '\0']),
                        "Invalid convar"
                    );
                }
            }
        }

        for group in groups {
            let mut id = group;
            let mut depth = 0;
            while let Some(parent) = parents.get(id) {
                depth += 1;
                ensure!(
                    depth <= 16 && *parent != group,
                    "Cyclic or excessively nested toggle groups"
                );
                id = parent;
            }
        }
        for file in pack.files.values() {
            let mut names = BTreeSet::new();
            ensure!(
                (1..=99).contains(&file.num) && !file.parts.is_empty(),
                "Invalid pak slot"
            );
            for p in &file.parts {
                ensure!(
                    safe_name(&p.name)
                        && p.name.starts_with(&format!("pak{:02}_", file.num))
                        && names.insert(&p.name),
                    "Invalid part {}",
                    p.name
                );
                ensure!(
                    (1..=2_147_483_648).contains(&p.size) && (1..=2_147_483_648).contains(&p.csize),
                    "Invalid file size"
                );
                ensure!(
                    p.sha256.len() == 64 && p.sha256.bytes().all(|b| b.is_ascii_hexdigit()),
                    "Invalid SHA-256 for {}",
                    p.name
                );
                ensure!(
                    !p.urls().is_empty()
                        && p.urls()
                            .iter()
                            .all(|u| safe_path(u) && u.starts_with("/dl/pack/")),
                    "Unsafe pack link"
                );
            }
        }
        let r = pack.resolve(&pack.selection(None))?;
        crate::config::gameinfo(&pack.gameinfo, &r, "")?;
        Ok(pack)
    }

    pub fn explicit_selection(&self, code: &str) -> Result<Selection> {
        if code == "none" {
            return Ok(self.selection(Some("")));
        }
        let mut seen = BTreeSet::new();
        for token in code.split(',') {
            let (id, value) = token
                .split_once(':')
                .map_or((token, None), |(k, v)| (k, Some(v)));
            ensure!(seen.insert(id), "Duplicate pack option {id}");
            if id == "fov" {
                ensure!(
                    value.is_some_and(|v| self
                        .base
                        .iter()
                        .filter_map(|x| x.fov.as_ref())
                        .any(|f| f.values().iter().any(|x| x == v))),
                    "Invalid FOV value in {token}"
                );
                continue;
            }
            let optional = self.option.iter().find(|x| x.id == id);
            let item = optional
                .or_else(|| self.base.iter().find(|x| x.id == id))
                .with_context(|| {
                    format!("Unknown pack option '{id}'. Use 'none' to clear optional mods.")
                })?;
            let valid = match value {
                None | Some("off" | "false") => optional.is_some(),
                Some(v) => item.choice.iter().any(|c| c.id == v),
            };
            ensure!(valid, "Invalid pack choice '{token}'");
        }
        Ok(self.selection(Some(code)))
    }

    pub fn selection(&self, code: Option<&str>) -> Selection {
        let mut s = Selection {
            video: true,
            ..Default::default()
        };
        for item in &self.option {
            if if code.is_none() {
                item.on
            } else {
                item.gameinfo_else.is_some()
            } {
                s.enabled.insert(item.id.clone());
            }
        }
        for token in code.unwrap_or("").split(',') {
            let (id, v) = token.split_once(':').unwrap_or((token, ""));
            if id == "fov" {
                if self
                    .base
                    .iter()
                    .filter_map(|b| b.fov.as_ref())
                    .any(|f| f.default != v && f.values().iter().any(|x| x == v))
                {
                    s.fov = Some(v.into());
                }
                continue;
            }
            let Some(item) = self.option.iter().chain(&self.base).find(|o| o.id == id) else {
                continue;
            };
            if matches!(v, "off" | "false") {
                s.enabled.remove(id);
                continue;
            }
            if self.option.iter().any(|o| o.id == id) {
                s.enabled.insert(id.into());
            }
            if item.choice.iter().any(|c| c.id == v) {
                s.choices.insert(id.into(), v.into());
            }
        }
        s
    }

    pub fn encode(&self, s: &Selection) -> String {
        let mut tokens = vec![];
        for b in &self.base {
            if let Some(c) = s.chosen(b)
                && Some(&c.id) != b.default_choice().map(|x| &x.id)
            {
                tokens.push(format!("{}:{}", b.id, c.id));
            }
        }
        for o in &self.option {
            if s.enabled.contains(&o.id) && o.gameinfo_else.is_none() {
                tokens.push(match s.chosen(o) {
                    Some(c) => format!("{}:{}", o.id, c.id),
                    None => o.id.clone(),
                });
            }
        }
        for o in &self.option {
            if o.gameinfo_else.is_some() && !s.enabled.contains(&o.id) {
                tokens.push(format!("{}:off", o.id));
            }
        }
        if let Some(v) = &s.fov {
            tokens.push(format!("fov:{v}"));
        }
        tokens.join(",")
    }

    pub fn resolve(&self, s: &Selection) -> Result<Resolved<'_>> {
        let mut r = Resolved::default();
        let mut flags: Vec<_> = self
            .option
            .iter()
            .filter(|o| s.enabled.contains(&o.id))
            .filter_map(|o| o.flag.clone())
            .collect();
        for c in self.base.iter().filter_map(|b| s.chosen(b)) {
            flags.extend(c.flag.clone());
            r.lines.extend(c.gameinfo.clone());
            r.off.extend(c.gameinfo_off.clone());
        }
        flags.sort();
        let key = flags.join("+");
        for (base, item) in self
            .base
            .iter()
            .map(|b| (true, b))
            .chain(self.option.iter().map(|o| (false, o)))
        {
            if !base && !s.enabled.contains(&item.id) {
                if let Some(v) = &item.gameinfo_else {
                    r.lines.extend(v.clone());
                }
                continue;
            }
            if s.included(item) {
                continue;
            }
            let choice = if base { None } else { s.chosen(item) };
            for x in std::iter::once(item).chain(choice) {
                r.lines.extend(x.gameinfo.clone());
                r.off.extend(x.gameinfo_off.clone());
                let pak = x.variants.get(&key).or(x.pak.as_ref());
                for name in pak.into_iter().chain(&x.paks) {
                    let f = &self.files[name];
                    if let Some((_, other, _)) = r.paks.insert(f.num, (&item.id, name, f)) {
                        ensure!(
                            other == name,
                            "Invalid pack data. Slot {} is assigned twice.",
                            f.num
                        );
                    }
                }
            }
            if let (Some(f), Some(v)) = (&item.fov, &s.fov) {
                r.lines.insert(f.cvar.clone(), v.clone());
            }
        }
        r.off.retain(|k, _| !r.lines.contains_key(k));
        Ok(r)
    }

    pub fn estimate(&self, s: &Selection) -> [f64; 2] {
        let (mut base, mut more, mut count) = ([1.; 2], [1.; 2], 0_f64);
        let mut multiply = |f: [f64; 2], by: [f64; 2]| {
            for i in 0..2 {
                more[i] *= f[i] / by[i];
            }
            if f != by {
                count += 1.;
            }
        };
        for b in &self.base {
            for (n, f) in base.iter_mut().zip(b.factors()) {
                *n *= f;
            }
            if let (Some(c), Some(d)) = (s.chosen(b), b.default_choice()) {
                multiply(c.factors(), d.factors());
            }
        }
        for o in &self.option {
            if s.enabled.contains(&o.id) && !s.included(o) {
                multiply(
                    s.chosen(o).filter(|c| c.stats()).unwrap_or(o).factors(),
                    [1.; 2],
                );
            }
        }
        if let Some(k) = &self.est_scale
            && k.n > 1.
        {
            let t = ((count - 1.) / (k.n - 1.)).clamp(0., 1.);
            for (n, f) in more.iter_mut().zip([k.avg, k.low]) {
                *n = n.powf(1. + (f - 1.) * t);
            }
        }
        [base[0] * more[0] - 1., base[1] * more[1] - 1.]
    }
}
