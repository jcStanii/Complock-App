# CompLock

Install the [CompLock pack](https://deadlockconfig.com/) for Deadlock on Windows or Linux. Choose your HUD, field of view and performance mods, then update them individually or all at once.

**[Download for Windows](https://github.com/jcStanii/Complock-App/releases/latest/download/CompLock.exe)** · **[Download for Linux (x86-64)](https://github.com/jcStanii/Complock-App/releases/latest/download/CompLock-linux-x86_64.tar.gz)** · [Releases and checksums](https://github.com/jcStanii/Complock-App/releases/latest)

- **Windows** — Run `CompLock.exe`. No installer or administrator access required.
- **Linux** — Extract the archive, open the `CompLock` folder and run `./complock`.

Close Deadlock and check **Game folder**. If the path is wrong, click **Change** and select your Deadlock folder. Choose your options and click **Install**.

| Choose your pack | Update a mod |
| :---: | :---: |
| [![CompLock showing HUD options, field of view and the Install button](screenshots/install.png)](screenshots/install.png) | [![CompLock showing an available HUD++ update and the Update all button](screenshots/update.png)](screenshots/update.png) |

## Change or remove your pack

- **Apply** saves changes to your selection.
- **Update** updates one mod. **Update all** installs every available update for your pack.
- **More → Remove CompLock from the game** removes CompLock’s files and restores backed-up settings. Files you edited afterward stay in place.

## What changes

| Location | What CompLock does |
| --- | --- |
| `game/citadel/addons/` | Installs your selected mods in free VPK slots. It moves only its own files to keep the load order. |
| `game/citadel/gameinfo.gi` | Applies the pack’s engine settings and preserves existing mod search paths. |
| `video.txt` | **Recommended Video Settings** sets graphics quality to Low and render scale to 100% for Steam accounts on this PC. Turn it off before installing to keep your settings. Resolution and window mode stay unchanged. |
| `%LOCALAPPDATA%\CompLock-Rust\` or `~/.local/share/CompLock-Rust/` | Stores the game folder path, log and cached pack data. |

CompLock backs up settings before editing them. Backups are saved next to the original file with a `.complock-bak` suffix.

## Verify your download

The Windows executable is unsigned and may trigger a SmartScreen warning. Compare the result below with `SHA256SUMS.txt` from the [same release](https://github.com/jcStanii/Complock-App/releases).

```powershell
Get-FileHash .\CompLock.exe -Algorithm SHA256
```

On Linux, save the archive and `SHA256SUMS.txt` in the same folder and run `sha256sum --check --ignore-missing SHA256SUMS.txt`.

To build from source on either platform, install [Rust](https://rustup.rs/) and run `cargo build --release --locked`. The executable is in `target/release/`.

## Privacy

No account, telemetry or analytics. CompLock fetches pack updates from [deadlockconfig.com](https://deadlockconfig.com/) and verifies the signed pack data and each downloaded file before changing your game.

By [jcStanii](https://github.com/jcStanii) · [MIT license](LICENSE)
