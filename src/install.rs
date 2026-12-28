use crate::{
    config,
    files::{self, Change, Source, Stamp, regular, stamp},
    pack::{Pack, Resolved, SITE, Selection, safe_name},
    steam,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

mod slots;

const STATE_VERSION: u32 = 6;
pub const CHANGED: &str = "Configs were changed outside CompLock.";

#[derive(Serialize, Deserialize, Default, Debug)]
#[serde(default)]
struct Entry {
    src: String,
    #[serde(flatten)]
    stamp: Stamp,
    keep: bool,
}

#[derive(Serialize, Deserialize, Debug)]
struct Backup {
    index: u32,
    stamp: Stamp,
}

#[derive(Serialize, Deserialize, Debug)]
struct Setting {
    #[serde(flatten)]
    applied: Stamp,
    backup: Option<Backup>,
}

#[derive(Serialize, Deserialize, Default, Debug)]
#[serde(default)]
struct State {
    app: u32,
    pack: String,
    files: BTreeMap<String, Entry>,
    slots: slots::Layout,
    gameinfo: Option<Setting>,
    video: Option<bool>,
    render_scale: Option<u32>,
    videos: BTreeMap<String, Setting>,
    mods: Option<Stamp>,

    revision: u64,
    digest: String,
}

fn state(cit: &Path) -> Result<Option<(State, Stamp)>> {
    let dir = cit.join("addons");
    files::directory(&dir)?;
    let path = dir.join("complock.json");
    if !regular(&path)? {
        return Ok(None);
    }
    let text = fs::read_to_string(path)?;
    let mut data: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .context("Cannot read existing CompLock state")?;
    let legacy = matches!(data["app"].as_u64(), Some(1..=4));
    if legacy && data["gameinfo"]["size"].as_i64() == Some(-1) {
        data["gameinfo"] = serde_json::Value::Null;
    }
    let mut st: State = serde_json::from_value(data).context("Invalid CompLock state")?;
    ensure!(
        (1..=STATE_VERSION).contains(&st.app) && st.files.keys().all(|s| safe_name(s)),
        "Unrecognized or unsafe CompLock state"
    );
    ensure!(
        st.slots
            .iter()
            .all(|(key, slot)| (1..=99).contains(key) && (1..=99).contains(slot))
            && st.slots.values().is_sorted_by(|a, b| a < b),
        "Invalid saved CompLock slots"
    );
    if legacy {
        for entry in st.files.values_mut() {
            entry.keep = true;
        }
        st.mods = None;
        for setting in st.gameinfo.iter_mut().chain(st.videos.values_mut()) {
            setting.backup = None;
        }
    }
    Ok(Some((st, Stamp::bytes(text.as_bytes()))))
}

pub fn has_installation(cit: &Path) -> bool {
    matches!(state(cit), Ok(Some(_)))
}

fn mods_code(cit: &Path) -> Option<String> {
    let text = fs::read_to_string(cit.join("addons/mods.txt")).ok()?;
    if !text.starts_with("CompLock") {
        return None;
    }
    Some(
        text.split_once("?pack=")?
            .1
            .split(['#', '\r', '\n'])
            .next()?
            .into(),
    )
}

pub fn installed(pack: &Pack, cit: &Path) -> Result<Selection> {
    let st = state(cit)?.map(|(st, _)| st);
    let code = st
        .as_ref()
        .map(|s| s.pack.clone())
        .or_else(|| mods_code(cit));
    let mut s = pack.selection(code.as_deref());
    if let Some(v) = st.and_then(|st| st.video) {
        s.video = v;
    }
    Ok(s)
}

fn mods_txt(r: &Resolved, code: &str, layout: &slots::Layout, include_settings: bool) -> String {
    let mut text = String::from(
        "CompLock pack, made with the Pack Builder. Remove CompLock from the app to keep pre-existing mods.\r\n\r\n",
    );
    for (num, (_, src, f)) in &r.paks {
        let parts = f
            .parts
            .iter()
            .map(|p| slots::local_name(&p.name, layout[num]))
            .collect::<Vec<_>>()
            .join(" + ");
        text += &format!("{parts}  {}  ({src})\r\n", f.title);
    }
    if include_settings {
        text += "\r\ngameinfo.gi: CompLock's\r\n";
        for (k, v) in &r.lines {
            text += &format!("  \"{k}\" \"{v}\"\r\n");
        }
        for (k, v) in &r.off {
            text += &format!("  // \"{k}\" \"{v}\"  (commented out)\r\n");
        }
    }
    let key = if code.is_empty() { "none" } else { code };
    text + &format!("\r\nThis pack in the Pack Builder: {SITE}/?pack={key}#build\r\n")
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Row {
    Installed,
    Update,
    Changed,
}

#[derive(Default)]
pub struct Plan {
    pub rows: BTreeMap<String, Row>,
    pub installed: bool,
    pub pending: bool,
    pub changed: bool,
    pub repairs: Vec<String>,
    pub bytes: u64,
    pub changes: Vec<Change>,
    pub preserved: Vec<String>,

    inputs: BTreeMap<PathBuf, Option<Stamp>>,
    slots: Option<BTreeSet<String>>,
}

impl Plan {
    pub fn current(&self) -> bool {
        self.changes.is_empty()
    }

    fn start(cit: &Path) -> Result<(Self, State)> {
        let prior = state(cit)?;
        let mut plan = Self {
            installed: prior.is_some(),
            ..Default::default()
        };
        let (st, before) = prior.unzip();
        plan.inputs.insert(cit.join("addons/complock.json"), before);
        Ok((plan, st.unwrap_or_default()))
    }

    pub fn state_stamp(&self, cit: &Path) -> Option<&Stamp> {
        self.inputs
            .get(&cit.join("addons/complock.json"))
            .and_then(Option::as_ref)
    }

    pub fn validate_state(&self, cit: &Path) -> Result<()> {
        files::directory(&cit.join("addons"))?;
        ensure!(
            stamp(&cit.join("addons/complock.json"))?.as_ref() == self.state_stamp(cit),
            "Saved selection changed. Please retry."
        );
        Ok(())
    }

    pub fn validate(&self, cit: &Path) -> Result<()> {
        files::directory(&cit.join("addons"))?;
        if let Some(names) = &self.slots {
            ensure!(
                &slots::names(&cit.join("addons"))? == names,
                "Mods changed during the check. Please retry."
            );
        }
        for change in &self.changes {
            ensure!(
                self.inputs.get(&change.path).unwrap_or(&None) == &change.before,
                "Inconsistent plan for {}",
                change.path.display()
            );
            if !self.inputs.contains_key(&change.path) {
                ensure!(
                    !regular(&change.path)?,
                    "A backup appeared at {}. Please retry.",
                    change.path.display()
                );
            }
        }
        for (path, before) in &self.inputs {
            files::directory(path.parent().context("Missing game folder")?)?;
            ensure!(
                stamp(path)? == *before,
                "{} changed during the check. Please retry.",
                path.display()
            );
        }
        Ok(())
    }

    fn outside(&mut self, row: &str, repairable: bool) {
        self.changed = true;
        self.rows.insert(row.into(), Row::Changed);
        if repairable {
            self.repairs.push(row.into());
        }
    }

    fn observe(&mut self, path: &Path) -> Result<Option<Stamp>> {
        if let Some(before) = self.inputs.get(path) {
            return Ok(before.clone());
        }
        let before = stamp(path)?;
        self.inputs.insert(path.to_owned(), before.clone());
        Ok(before)
    }

    fn put(&mut self, path: &Path, data: &[u8]) {
        let before = self.inputs[path].clone();
        if before.as_ref() != Some(&Stamp::bytes(data)) {
            self.changes
                .push(Change::data(path, before, data.to_owned()));
        }
    }

    fn settings(
        &mut self,
        path: &Path,
        current: &str,
        want: &str,
        previous: Option<Setting>,
    ) -> Result<Option<Setting>> {
        let before = Stamp::bytes(current.as_bytes());
        self.inputs.insert(path.to_owned(), Some(before.clone()));
        if current == want {
            return Ok(previous);
        }

        let mut backup = None;
        if let Some(old) = previous
            && old.applied == before
            && let Some(saved) = old.backup
            && self.observe(&backup_path(path, saved.index))?.as_ref() == Some(&saved.stamp)
        {
            backup = Some(saved);
        }
        if backup.is_none() {
            let mut index = 0;
            while regular(&backup_path(path, index))? {
                index = index.checked_add(1).context("Too many settings backups")?;
            }
            self.changes.push(Change::data(
                &backup_path(path, index),
                None,
                current.as_bytes().to_vec(),
            ));
            backup = Some(Backup {
                index,
                stamp: before.clone(),
            });
        }
        self.changes
            .push(Change::data(path, Some(before), want.as_bytes().to_vec()));
        Ok(Some(Setting {
            applied: Stamp::bytes(want.as_bytes()),
            backup,
        }))
    }
}

fn backup_path(path: &Path, index: u32) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".complock-bak");
    if index != 0 {
        name.push(format!(".{index}"));
    }
    name.into()
}

fn owned(entry: Option<&Entry>, have: &Stamp) -> bool {
    entry.is_some_and(|e| !e.keep && e.stamp == *have)
}

pub fn plan(
    pack: &Pack,
    cit: &Path,
    s: &Selection,
    only: Option<&str>,
    roots: &[PathBuf],
) -> Result<Plan> {
    let (mut plan, mut st) = Plan::start(cit)?;
    let dir = cit.join("addons");
    ensure!(
        pack.revision >= st.revision,
        "Installed pack revision {} is newer than {}. Refresh the feed before applying changes.",
        st.revision,
        pack.revision
    );
    ensure!(
        st.revision != pack.revision || st.digest.is_empty() || pack.digest == st.digest,
        "Pack data differs from the installed revision. Refresh the feed."
    );
    let code = pack.encode(s);
    if only.is_some() {
        ensure!(plan.installed, "Install the pack before updating a row");
        ensure!(
            pack.encode(&pack.selection(Some(&st.pack))) == code,
            "Saved selection changed. Refresh before updating a row."
        );
    }
    plan.pending = !plan.installed || st.pack != code || st.video != Some(s.video);
    let r = pack.resolve(s)?;
    let selected = |id: &str| only.is_none_or(|name| name == id);
    let layout = slots::arrange(&mut plan, &dir, &mut st, &r, only)?;
    let relocated = layout
        .iter()
        .any(|(key, slot)| st.slots.get(key).unwrap_or(key) != slot);

    let gi = cit.join("gameinfo.gi");
    ensure!(regular(&gi)?, "Missing gameinfo.gi");
    let current = fs::read_to_string(&gi)?;

    let lower = current.to_ascii_lowercase();
    let foreign = lower.contains("// grimoire-perf") || lower.contains("// dmm-perf");
    let edited = st
        .gameinfo
        .as_ref()
        .is_some_and(|last| !last.applied.matches(&Stamp::bytes(current.as_bytes())))
        && !config::gameinfo(&pack.gameinfo, &r, &current).is_ok_and(|want| want == current);
    let repair = edited && !foreign && only == Some("gameinfo");
    let external = foreign || (edited && !repair);
    if plan.installed && external {
        plan.outside("gameinfo", !foreign);
    }
    let active = if selected("gameinfo") && !external {
        let want = config::gameinfo(&pack.gameinfo, &r, &current)?;
        if current == want {
            plan.rows.insert("gameinfo".into(), Row::Installed);
        } else if plan.installed && st.pack == code {
            plan.rows.insert("gameinfo".into(), Row::Update);
        }
        st.gameinfo = plan.settings(&gi, &current, &want, st.gameinfo.take())?;
        want
    } else {
        current
    };
    if selected("video") && s.video {
        files::directory(&cit.join("cfg"))?;
        let mut seen = false;
        let mut changed = false;
        let mut outside = false;
        for path in steam::videos(roots, cit, config::user_video(&active))? {
            if !regular(&path)? {
                continue;
            }
            let video_error = || {
                format!(
                    "Couldn’t read video.txt. Turn off {} to continue. File {}",
                    config::VIDEO_TITLE,
                    path.display()
                )
            };
            let text = fs::read_to_string(&path).with_context(video_error)?;
            let low = config::video(&text).with_context(video_error)?;
            seen = true;
            let key = path
                .to_str()
                .context("Steam path is not valid UTF-8")?
                .to_owned();
            if text != low
                && only.is_none()
                && st.video == Some(true)
                && !st
                    .videos
                    .get(&key)
                    .is_some_and(|last| last.applied.matches(&Stamp::bytes(text.as_bytes())))
            {
                outside = true;
                continue;
            }
            changed |= text != low;
            if let Some(record) = plan.settings(&path, &text, &low, st.videos.remove(&key))? {
                st.videos.insert(key, record);
            }
        }
        if outside {
            plan.outside("video", true);
        } else if seen && !changed {
            plan.rows.insert("video".into(), Row::Installed);
        } else if changed && st.video == Some(true) {
            plan.rows.insert("video".into(), Row::Update);
        }
        st.render_scale = Some(100);
    }
    if only.is_none() {
        st.pack = code;
        st.video = Some(s.video);
    }
    let idle = plan.changed && !plan.pending && plan.changes.is_empty();
    if (only.is_none() && !idle) || relocated || repair {
        let mods = dir.join("mods.txt");
        let before = plan.observe(&mods)?;
        if before.is_none() || before == st.mods {
            let content = mods_txt(&r, &st.pack, &layout, !external);
            plan.put(&mods, content.as_bytes());
            st.mods = Some(Stamp::bytes(content.as_bytes()));
        } else {
            st.mods = None;
        }
    }
    if only.is_none() || !plan.changes.is_empty() {
        st.slots = layout;
        st.app = STATE_VERSION;
        st.revision = pack.revision;
        st.digest = pack.digest.clone();
        plan.put(&dir.join("complock.json"), &serde_json::to_vec_pretty(&st)?);
    }
    if plan.rows.values().all(|r| *r != Row::Update) && !plan.current() {
        plan.pending = true;
    }
    Ok(plan)
}

fn restore(plan: &mut Plan, path: &Path, previous: &Setting) -> Result<()> {
    let Some(saved) = &previous.backup else {
        plan.preserved
            .push(format!("{} (no verified backup)", path.display()));
        return Ok(());
    };
    let bak = backup_path(path, saved.index);
    let current = plan.observe(path)?;
    if current.as_ref() != Some(&previous.applied)
        || plan.observe(&bak)?.as_ref() != Some(&saved.stamp)
    {
        plan.preserved
            .push(format!("{} (file or backup changed)", path.display()));
        return Ok(());
    }
    plan.changes.push(Change {
        path: path.to_owned(),
        before: current,
        source: Source::Copy(bak.clone(), saved.stamp.clone()),
    });
    plan.changes.push(Change::delete(bak, saved.stamp.clone()));
    Ok(())
}

pub fn removal(cit: &Path, roots: &[PathBuf]) -> Result<Plan> {
    let (mut plan, st) = Plan::start(cit)?;
    if !plan.installed {
        return Ok(plan);
    }
    let dir = cit.join("addons");
    for (n, e) in st.files {
        let path = dir.join(&n);
        if let Some(h) = plan.observe(&path)?
            && owned(Some(&e), &h)
        {
            plan.changes.push(Change::delete(path, h));
        }
    }
    let mods = dir.join("mods.txt");
    if let Some(h) = plan.observe(&mods)? {
        if Some(&h) == st.mods.as_ref() {
            plan.changes.push(Change::delete(mods, h));
        } else {
            plan.preserved.push("mods.txt".into());
        }
    }
    if let Some(last) = st.gameinfo {
        restore(&mut plan, &cit.join("gameinfo.gi"), &last)?;
    }
    if !st.videos.is_empty() {
        let mut videos = st.videos;
        for path in steam::videos(roots, cit, false)?
            .into_iter()
            .chain(steam::videos(roots, cit, true)?)
        {
            if let Some(last) = videos.remove(path.to_string_lossy().as_ref()) {
                restore(&mut plan, &path, &last)?;
            }
        }
        for path in videos.keys() {
            plan.preserved
                .push(format!("{path} (account unavailable, backup retained)"));
        }
    }
    let path = dir.join("complock.json");
    let before = plan.state_stamp(cit).context("State disappeared")?.clone();
    plan.changes.push(Change::delete(path, before));
    Ok(plan)
}
