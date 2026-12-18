use anyhow::{Context, Result, bail};
use regex::Regex;
use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

const APP_ID: &str = "1422450";

pub fn home() -> PathBuf {
    env::var_os("COMPLOCK_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            dirs::data_local_dir()
                .unwrap_or_else(env::temp_dir)
                .join("CompLock-Rust")
        })
}

pub fn roots() -> Vec<PathBuf> {
    if let Some(root) = env::var_os("COMPLOCK_STEAM") {
        return vec![root.into()];
    }
    let mut roots = vec![];
    #[cfg(windows)]
    {
        use winreg::{RegKey, enums::*};
        for (hive, key, value) in [
            (HKEY_CURRENT_USER, r"Software\Valve\Steam", "SteamPath"),
            (
                HKEY_LOCAL_MACHINE,
                r"SOFTWARE\WOW6432Node\Valve\Steam",
                "InstallPath",
            ),
            (HKEY_LOCAL_MACHINE, r"SOFTWARE\Valve\Steam", "InstallPath"),
        ] {
            if let Ok(p) = RegKey::predef(hive)
                .open_subkey(key)
                .and_then(|k| k.get_value::<String, _>(value))
            {
                roots.push(PathBuf::from(p));
            }
        }
        roots.push(PathBuf::from(r"C:\Program Files (x86)\Steam"));
    }
    #[cfg(not(windows))]
    {
        if let Some(d) = dirs::data_dir() {
            roots.push(d.join("Steam"));
        }
        if let Some(h) = dirs::home_dir() {
            for s in [
                ".steam/steam",
                ".steam/root",
                ".steam/debian-installation",
                ".local/share/Steam",
                ".var/app/com.valvesoftware.Steam/.local/share/Steam",
                "snap/steam/common/.local/share/Steam",
            ] {
                roots.push(h.join(s));
            }
        }
    }
    let mut unique = vec![];
    for root in roots {
        if let Ok(r) = root.canonicalize()
            && !unique.contains(&r)
        {
            unique.push(r);
        }
    }
    unique
}

pub fn citadel(dir: &Path) -> Option<PathBuf> {
    let root = dir.canonicalize().ok()?;
    for sub in ["game/citadel", "citadel", ""] {
        let candidate = root.join(sub);
        if candidate
            .file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case("citadel"))
            && candidate.join("gameinfo.gi").is_file()
            && let Ok(cit) = candidate.canonicalize()
            && cit.starts_with(&root)
            && cit
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|n| component_is(n, "game"))
        {
            return Some(cit);
        }
    }
    None
}

fn component_is(name: &std::ffi::OsStr, expected: &str) -> bool {
    if cfg!(windows) {
        name.eq_ignore_ascii_case(expected)
    } else {
        name == expected
    }
}

pub fn display_path(cit: &Path) -> String {
    game_root(cit)
        .display()
        .to_string()
        .trim_start_matches(r"\\?\")
        .to_string()
}

fn game_root(cit: &Path) -> &Path {
    if let Some(parent) = cit.parent()
        && parent.file_name().is_some_and(|n| component_is(n, "game"))
    {
        return parent.parent().unwrap_or(cit);
    }
    cit
}

pub fn discover(roots: &[PathBuf]) -> Option<PathBuf> {
    let path = Regex::new(r#"(?im)^[ \t]*"(?:path|\d+)"\s+"([^"\r\n]+)""#).unwrap();
    let dir = Regex::new(r#"(?i)"installdir"\s+"([^"/\\:]+)""#).unwrap();
    let mut libraries = roots.to_vec();
    for root in roots {
        for vdf in ["steamapps/libraryfolders.vdf", "config/libraryfolders.vdf"] {
            if let Ok(text) = fs::read_to_string(root.join(vdf)) {
                for cap in path.captures_iter(&text) {
                    let lib = PathBuf::from(cap[1].replace(r"\\", r"\"));
                    if lib.is_absolute() && !libraries.contains(&lib) {
                        libraries.push(lib);
                    }
                }
            }
        }
    }
    for library in libraries {
        let apps = library.join("steamapps");
        let manifest =
            fs::read_to_string(apps.join(format!("appmanifest_{APP_ID}.acf"))).unwrap_or_default();
        let name = dir
            .captures(&manifest)
            .map(|c| c[1].to_string())
            .unwrap_or_else(|| "Deadlock".into());
        if matches!(name.as_str(), "." | "..") {
            continue;
        }
        let d = apps.join("common").join(name).join("game/citadel");
        if d.join("gameinfo.gi").is_file() {
            return d.canonicalize().ok();
        }
    }
    None
}

pub fn find() -> Option<PathBuf> {
    if let Some(d) = env::var_os("COMPLOCK_GAME") {
        return citadel(Path::new(&d));
    }
    fs::read_to_string(home().join("game.txt"))
        .ok()
        .and_then(|d| citadel(Path::new(d.trim())))
        .or_else(|| discover(&roots()))
}

pub fn videos(roots: &[PathBuf], cit: &Path, user: bool) -> Result<Vec<PathBuf>> {
    if !user {
        crate::files::directory(&cit.join("cfg"))?;
        return Ok(vec![cit.join("cfg/video.txt")]);
    }
    let mut out = vec![];
    for root in roots {
        let userdata = root.join("userdata");
        crate::files::directory(&userdata)?;
        let entries = match fs::read_dir(&userdata) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => {
                return Err(e).with_context(|| {
                    format!("Cannot scan Steam accounts in {}", userdata.display())
                });
            }
        };
        for acct in entries {
            let acct = acct.context("Cannot read Steam account entry")?;
            if !acct
                .file_name()
                .to_string_lossy()
                .bytes()
                .all(|c| c.is_ascii_digit())
            {
                continue;
            }
            let mut dir = acct.path();
            crate::files::directory(&dir)?;
            for name in [APP_ID, "local", "cfg"] {
                dir.push(name);
                crate::files::directory(&dir)?;
            }
            let file = dir.join("video.txt");
            if crate::files::regular(&file)? && !out.contains(&file) {
                out.push(file);
            }
        }
    }
    Ok(out)
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum GameStatus {
    Stopped,
    Running,
    Unknown,
}

fn candidate(name: &str) -> bool {
    let n = name.trim().to_ascii_lowercase();
    matches!(
        n.trim_end_matches(".exe"),
        "deadlock" | "project8" | "citadel"
    )
}

fn under_root(path: &Path, root: &Path) -> bool {
    #[cfg(windows)]
    {
        let mut components = path.components();
        root.components().all(|component| {
            components
                .next()
                .is_some_and(|c| c.as_os_str().eq_ignore_ascii_case(component.as_os_str()))
        })
    }
    #[cfg(not(windows))]
    path.starts_with(root)
}

fn classify(cit: &Path, paths: impl IntoIterator<Item = Option<PathBuf>>) -> GameStatus {
    let mut status = GameStatus::Stopped;
    for p in paths {
        match p {
            Some(_) if game_root(cit) == cit => status = GameStatus::Unknown,
            Some(path) if under_root(&path, game_root(cit)) => return GameStatus::Running,
            Some(_) => (),
            None => status = GameStatus::Unknown,
        }
    }
    status
}

#[cfg(target_os = "linux")]
fn launcher(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "wine" | "wine64" | "wine-preloader" | "wine64-preloade" | "wine64-preloader" | "proton"
    )
}

#[cfg(target_os = "linux")]
fn processes() -> io::Result<Vec<Option<PathBuf>>> {
    let mut out = vec![];
    for entry in fs::read_dir("/proc")? {
        let dir = entry?.path();
        if dir
            .file_name()
            .unwrap()
            .to_string_lossy()
            .parse::<u32>()
            .is_err()
        {
            continue;
        }
        let name = match fs::read(dir.join("comm")) {
            Ok(name) => name,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        let comm = String::from_utf8_lossy(&name);
        let named_game = candidate(&comm);
        let exe = fs::read_link(dir.join("exe")).ok();
        let binary = exe
            .as_ref()
            .and_then(|p| p.file_name()?.to_str())
            .unwrap_or_default();
        if candidate(binary) {
            out.push(exe.and_then(|p| p.canonicalize().ok()));
            continue;
        }
        if !named_game && !launcher(&comm) && !launcher(binary) {
            continue;
        }
        let cmdline = fs::read(dir.join("cmdline")).unwrap_or_default();
        let mut identified = false;
        for arg in cmdline.split(|&b| b == 0) {
            let Ok(arg) = std::str::from_utf8(arg) else {
                continue;
            };
            let arg = arg.replace('\\', "/");
            let path = Path::new(
                arg.strip_prefix("Z:")
                    .or_else(|| arg.strip_prefix("z:"))
                    .unwrap_or(&arg),
            );
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !candidate(name) {
                continue;
            }
            let path = dir.join("cwd").join(path);
            if path.is_file() {
                identified = true;
                out.push(path.canonicalize().ok());
            } else if name.to_ascii_lowercase().ends_with(".exe") && dir.exists() {
                identified = true;
                out.push(None);
            }
        }
        if named_game && !identified && dir.exists() {
            out.push(None);
        }
    }
    Ok(out)
}

#[cfg(windows)]
fn processes() -> io::Result<Vec<Option<PathBuf>>> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_NO_MORE_FILES, INVALID_HANDLE_VALUE},
        System::{Diagnostics::ToolHelp::*, Threading::*},
    };
    let mut out = vec![];

    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of_val(&e) as u32;
        let mut ok = Process32FirstW(snap, &mut e);
        while ok != 0 {
            let n = e
                .szExeFile
                .iter()
                .position(|&x| x == 0)
                .unwrap_or(e.szExeFile.len());
            if candidate(&String::from_utf16_lossy(&e.szExeFile[..n])) {
                let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, e.th32ProcessID);
                let mut path = None;
                if !p.is_null() {
                    let mut buf = vec![0u16; 32768];
                    let mut len = buf.len() as u32;
                    if QueryFullProcessImageNameW(p, 0, buf.as_mut_ptr(), &mut len) != 0 {
                        path = PathBuf::from(String::from_utf16_lossy(&buf[..len as usize]))
                            .canonicalize()
                            .ok();
                    }
                    CloseHandle(p);
                }
                out.push(path);
            }
            ok = Process32NextW(snap, &mut e);
        }
        let error = io::Error::last_os_error();
        CloseHandle(snap);
        if error.raw_os_error() != Some(ERROR_NO_MORE_FILES as i32) {
            return Err(error);
        }
    }
    Ok(out)
}

#[cfg(not(any(target_os = "linux", windows)))]
fn processes() -> io::Result<Vec<Option<PathBuf>>> {
    Err(io::ErrorKind::Unsupported.into())
}

pub fn check_closed(cit: &Path) -> Result<()> {
    match processes()
        .map(|v| classify(cit, v))
        .unwrap_or(GameStatus::Unknown)
    {
        GameStatus::Stopped => Ok(()),
        GameStatus::Running => bail!("Deadlock is running. Close it, then try again."),
        GameStatus::Unknown => bail!(
            "Couldn’t verify whether Deadlock is running. Check process permissions and retry. No changes made."
        ),
    }
}
