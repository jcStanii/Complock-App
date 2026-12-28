#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod app;
mod config;
mod feed;
mod files;
mod install;
mod net;
mod pack;
mod steam;
mod ui;
use anyhow::{Context, Result, ensure};
use std::{
    env, fs,
    path::{Path, PathBuf},
};

fn log(text: &str) {
    use std::io::Write;
    let dir = steam::home();
    let _ = fs::create_dir_all(&dir);
    let path = dir.join("log.txt");
    let rotate = path.metadata().is_ok_and(|m| m.len() > 200_000);
    if let Ok(mut f) = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(rotate)
        .append(!rotate)
        .open(path)
    {
        let _ = writeln!(f, "{:?}  {}", std::time::SystemTime::now(), text);
    }
}

fn cli(args: &[String]) -> Result<()> {
    let cmd = args[0].as_str();
    if cmd == "--verify-feed" {
        let path = Path::new(args.get(1).context("Supply a JSON file")?);
        let sig = Path::new(args.get(2).context("Supply its signature file")?);
        let pack = feed::verify_files(path, sig)?;
        println!(
            "Verified pack revision {} with {} files",
            pack.revision,
            pack.files.len()
        );
        return Ok(());
    }
    if cmd == "--prepare-feed" {
        let input = Path::new(args.get(1).context("Supply the site builder's JSON file")?);
        let root = Path::new(args.get(2).context("Supply the published site root")?);
        net::prepare_feed(input, root)?;
        println!("Wrote {}", root.join("pack-data.json").display());
        return Ok(());
    }
    if cmd == "--validate" {
        let p = pack::Pack::parse(&fs::read_to_string(
            args.get(1).context("Supply the path to pack-data.json")?,
        )?)?;
        println!("Valid pack with {} files", p.files.len());
        return Ok(());
    }
    if !matches!(
        cmd,
        "--look" | "--install" | "--apply" | "--update" | "--remove"
    ) {
        println!(
            "complock [--look|--install|--apply|--update|--remove] GAME_FOLDER [PACK_CODE or ROW_ID]\ncomplock --verify-feed pack-data.json pack-data.json.sig\ncomplock --validate pack-data.json\ncomplock --prepare-feed builder.json PUBLIC_ROOT\ncomplock --screenshot window.png"
        );
        ensure!(matches!(cmd, "--help" | "-h"), "Unknown command");
        return Ok(());
    }
    ensure!(
        args.len() <= if cmd == "--remove" { 2 } else { 3 },
        "Unexpected extra argument"
    );
    let cit = steam::citadel(Path::new(
        args.get(1).context("Supply the Deadlock game folder")?,
    ))
    .context("Deadlock’s game/citadel/gameinfo.gi was not found")?;
    println!("Game folder: {}", steam::display_path(&cit));
    let roots = steam::roots();
    if cmd == "--remove" {
        let removal = install::removal(&cit, &roots)?;
        files::execute(&cit, None, &removal, |_| {})?;
        println!(
            "Removed {} entries. Preserved {:?}",
            removal.changes.len(),
            removal.preserved
        );
        return Ok(());
    }
    let loaded = feed::load()?;
    if let Some(warning) = loaded.warning {
        eprintln!("{warning}");
    }
    let p = &loaded.pack;
    let mut s = install::installed(p, &cit)?;
    let mut only = None;
    if cmd == "--update" {
        if let Some(row) = args.get(2).filter(|id| *id != "all") {
            ensure!(
                row == "video" || p.base.iter().chain(&p.option).any(|o| o.id == *row),
                "Unknown row"
            );
            only = Some(row.as_str());
        }
    } else if let Some(code) = args.get(2) {
        let video = s.video;
        s = p.explicit_selection(code)?;
        s.video = video;
    }
    if env::var("COMPLOCK_VIDEO").as_deref() == Ok("0") {
        s.video = false;
    }
    let plan = install::plan(p, &cit, &s, only, &roots)?;
    println!(
        "{} | pack {} | installed {} | up to date {} | download {} bytes",
        loaded.source,
        p.encode(&s),
        plan.installed,
        plan.current() && !plan.changed,
        plan.bytes
    );
    if plan.changed {
        eprintln!("{}", install::CHANGED);
        for row in &plan.repairs {
            eprintln!("Run --update GAME_FOLDER {row} to repair {row}.");
        }
    }
    for change in &plan.changes {
        println!("  {}", change.path.display());
    }
    if cmd == "--look" {
        return Ok(());
    }
    files::execute(&cit, Some(p), &plan, |_| {})?;
    println!("Complete.");
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    if args.is_empty() {
        return app::launch(None);
    }
    if args[0] == "--screenshot" {
        return app::launch(Some(PathBuf::from(
            args.get(1).context("Supply the PNG output path")?,
        )));
    }
    #[cfg(all(windows, not(debug_assertions)))]
    unsafe {
        windows_sys::Win32::System::Console::AttachConsole(
            windows_sys::Win32::System::Console::ATTACH_PARENT_PROCESS,
        );
    }
    cli(&args)
}
