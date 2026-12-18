use super::{Entry, Plan, Row, State, owned};
use crate::{
    files::{Change, Source, Stamp},
    pack::{Pak, Resolved},
};
use anyhow::{Context, Result, ensure};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

pub(super) type Layout = BTreeMap<u8, u8>;

pub(super) fn local_name(name: &str, slot: u8) -> String {
    format!("pak{slot:02}{}", &name[5..])
}

fn number(name: &str) -> Option<u8> {
    let bytes = name.as_bytes();
    if !bytes.get(..3)?.eq_ignore_ascii_case(b"pak") || !matches!(bytes.get(5), Some(b'_' | b'.')) {
        return None;
    }
    name.get(3..5)?.parse().ok()
}

pub(super) fn names(dir: &Path) -> Result<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    if dir.try_exists()? {
        for entry in fs::read_dir(dir)? {
            let name = entry?.file_name().to_string_lossy().into_owned();
            if name.to_ascii_lowercase().ends_with(".vpk") {
                names.insert(name);
            }
        }
    }
    Ok(names)
}

#[derive(Default)]
struct Inventory {
    owned: BTreeMap<String, Stamp>,
    foreign: BTreeSet<String>,
    occupied: BTreeSet<u8>,

    reusable: BTreeSet<(u8, u8)>,
}

impl Inventory {
    fn read(plan: &mut Plan, dir: &Path, st: &State, r: &Resolved<'_>) -> Result<Self> {
        let mut inv = Self::default();
        let names = names(dir)?;
        let mut counts = BTreeMap::<u8, usize>::new();
        for name in &names {
            if let Some(slot) = number(name) {
                *counts.entry(slot).or_default() += 1;
                if let Some(entry) = st.files.get(name)
                    && !entry.keep
                    && let Some(have) = plan.observe(&dir.join(name))?
                    && owned(Some(entry), &have)
                {
                    inv.owned.insert(name.clone(), have);
                    continue;
                }
                inv.occupied.insert(slot);
            }
            inv.foreign.insert(name.clone());
        }
        for &slot in &inv.occupied {
            for (&logical, (_, _, file)) in &r.paks {
                if counts[&slot] == file.parts.len() && inv.matches(plan, dir, slot, file)? {
                    inv.reusable.insert((logical, slot));
                }
            }
        }
        plan.slots = Some(names);
        Ok(inv)
    }

    fn matches(&self, plan: &mut Plan, dir: &Path, slot: u8, file: &Pak) -> Result<bool> {
        for part in &file.parts {
            let name = local_name(&part.name, slot);
            if !self.foreign.contains(&name) {
                return Ok(false);
            }
            let path = dir.join(name);
            let meta = path.symlink_metadata()?;

            if !meta.is_file()
                || meta.len() != part.size
                || plan.observe(&path)?.as_ref() != Some(&Stamp::part(part))
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn movable(&self, st: &State, old: u8, src: &str, file: &Pak) -> bool {
        let count = st
            .files
            .keys()
            .filter(|name| number(name) == Some(old))
            .count();
        count == file.parts.len()
            && file.parts.iter().all(|part| {
                let name = local_name(&part.name, old);
                self.owned.contains_key(&name) && st.files.get(&name).is_some_and(|e| e.src == src)
            })
    }

    fn layout(&self, r: &Resolved<'_>, st: &State, only: Option<&str>) -> Result<Layout> {
        let rows: Vec<_> = r.paks.iter().collect();
        let mut movable = BTreeSet::new();
        if let Some(row) = only {
            for (&logical, (id, src, file)) in &r.paks {
                let old = st.slots.get(&logical).copied().unwrap_or(logical);
                if *id != row && self.movable(st, old, src, file) {
                    movable.insert(logical);
                }
            }
        }
        let mut best = vec![None; rows.len() + 1];
        best[0] = Some((0u16, 0u16, 0u16, Vec::<u8>::new()));
        for slot in 1u8..=99 {
            for index in (0..rows.len().min(slot as usize)).rev() {
                let Some((moves, misses, distance, assigned)) = &best[index] else {
                    continue;
                };
                let (&logical, (id, _, _)) = rows[index];
                let reuse = self.reusable.contains(&(logical, slot));
                let untouched = only.is_some_and(|row| row != *id);
                let moved = untouched && slot != st.slots.get(&logical).copied().unwrap_or(logical);
                if untouched {
                    if moved && (!movable.contains(&logical) || self.occupied.contains(&slot)) {
                        continue;
                    }
                } else if self.occupied.contains(&slot) && !reuse {
                    continue;
                }
                let mut next = assigned.clone();
                next.push(slot);
                let score = (
                    moves + u16::from(moved),
                    misses + u16::from(!reuse),
                    distance + u16::from(slot.abs_diff(logical)),
                    next,
                );
                if best[index + 1].as_ref().is_none_or(|prev| score < *prev) {
                    best[index + 1] = Some(score);
                }
            }
        }
        let reason = if only.is_some() {
            "This row needs more space. Apply the full pack to reorganize CompLock files."
        } else {
            "Not enough free VPK slots (pak01–pak99). Disable an optional mod or free a slot in addons. No files changed."
        };
        let (_, _, _, slots) = best.pop().flatten().context(reason)?;
        Ok(r.paks.keys().copied().zip(slots).collect())
    }
}

pub(super) fn arrange(
    plan: &mut Plan,
    dir: &Path,
    st: &mut State,
    r: &Resolved<'_>,
    only: Option<&str>,
) -> Result<Layout> {
    if only.is_some() && !st.slots.is_empty() {
        ensure!(
            st.slots.keys().eq(r.paks.keys()),
            "The pack layout changed. Apply the full pack before updating one row."
        );
    }
    let inv = Inventory::read(plan, dir, st, r)?;
    let layout = inv.layout(r, st, only)?;
    let mut targets = BTreeSet::new();
    let mut previous = BTreeSet::new();
    for (&logical, (id, src, file)) in &r.paks {
        let slot = layout[&logical];
        let old = st.slots.get(&logical).copied().unwrap_or(logical);
        let shared = inv.reusable.contains(&(logical, slot));
        let untouched = only.is_some_and(|row| row != *id);
        if untouched && old == slot {
            continue;
        }
        previous.insert(old);
        let mut installed = true;
        let mut update = false;
        for (index, part) in file.parts.iter().enumerate() {
            let name = local_name(&part.name, slot);
            targets.insert(name.clone());
            if shared {
                st.files.remove(&name);
                continue;
            }
            let path = dir.join(&name);
            let before = plan.observe(&path)?;
            ensure!(
                before.is_none() || inv.owned.contains_key(&name),
                "{name} appeared during the check. Please retry."
            );
            let from = local_name(&part.name, old);
            let expected = if untouched {
                inv.owned
                    .get(&from)
                    .context("Missing verified source for relocation")?
                    .clone()
            } else {
                Stamp::part(part)
            };
            if before.as_ref() != Some(&expected) {
                installed = false;
                let source = if inv.owned.get(&from) == Some(&expected) {
                    plan.pending = true;
                    Source::Copy(dir.join(from), expected.clone())
                } else {
                    if st
                        .files
                        .get(&from)
                        .is_some_and(|e| !e.keep && e.src == *src)
                        && old == slot
                    {
                        update = true;
                    } else {
                        plan.pending = true;
                    }
                    plan.bytes += part.csize;
                    Source::Archive {
                        src: src.to_string(),
                        part: index,
                    }
                };
                plan.changes.push(Change {
                    path,
                    before,
                    source,
                });
            }
            st.files.insert(
                name,
                Entry {
                    src: src.to_string(),
                    stamp: expected,
                    keep: false,
                },
            );
        }
        if update {
            plan.rows.insert(id.to_string(), Row::Update);
        } else if installed {
            plan.rows.entry(id.to_string()).or_insert(Row::Installed);
        }
    }

    for name in st.files.keys().cloned().collect::<Vec<_>>() {
        if targets.contains(&name)
            || (only.is_some()
                && !previous.contains(&number(&name).context("Invalid state filename")?))
        {
            continue;
        }
        st.files.remove(&name);
        if let Some(have) = inv.owned.get(&name) {
            plan.changes
                .push(Change::delete(dir.join(name), have.clone()));
        }
    }
    Ok(layout)
}
