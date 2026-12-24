# Roblox Multi Instance

Run several of your own Roblox accounts at once on one computer. Free and open source.

<p align="center"><img src="docs/screenshots/demo.webp" width="900" alt="20 seconds of RMI: three accounts start with one click, the live wall shows every client, a preset starts, and an account's history opens"></p>

- **One click, all accounts.** Pick them, press Play, and each one starts in its game or private server.
- **Live wall.** A live picture of every running client on one page. Click one and it comes to the front.
- **Quiet AFK.** Minimized clients use little power and make no sound (Windows).
- **Back in seconds.** A dropped account is put back into its game, also while RMI is locked. Off by default.
- **Presets.** A saved set of accounts, game and graphics level, with one click or on the days and times you pick.
- **Grid Arrange.** Tiles all the windows on any monitor, in the order you pick.
- **Your logins stay with you.** One encrypted file on your computer. No server, no telemetry.

**[Download for Windows, macOS or Linux][latest]**. Windows 10 and 11 (x64) is the main platform, the other two have limits, listed under [Download](#download).

## Is it safe?

- **Your cookies** stay on your computer in one encrypted file, locked by your system and, if you want, a master password. How it works: [Security model](#security-model).
- **Windows may warn you.** The installer is not code-signed, so SmartScreen calls it unknown, and Defender sometimes guesses wrong. [Here is why and what to do](#windows-security-says-its-a-virus). All the code is here, so you can read it or build it yourself.
- **Your accounts.** RMI is unofficial and not affiliated with Roblox. Running several accounts and automating clients can break Roblox's Terms of Use. I can't promise that nothing happens to an account, so only use ones you own and can afford to lose. More: [Terms of Use](#terms-of-use).
- **Roblox updates** can break running several clients at any time, until I patch it.

## Why I made it

I've been playing Roblox for many years now, and there have been some good account managers, but none of them really stuck with me. So I made my own. This was more of a personal project on my end, and it's open source: you're free to modify it however you want, and pull requests are welcome if you want to make it better for everyone.

## Download

All downloads are on [GitHub Releases][latest], under Assets.

### Windows

Grab the `x64-setup.exe` installer (for example `Roblox.Multi.Instance_1.4.2_x64-setup.exe`) from the [latest release][latest] and run it. It installs for your user only. Its first page has "Add RMI to Windows Security exclusions" ticked: leave it ticked and it asks for admin once, so Windows Security stops deleting RMI ([here's why](#windows-security-says-its-a-virus)). Auto-updates never ask. An `.msi` is there too; it has no such box and may install somewhere else, so with it use the in-app "Add RMI to Windows Security" button instead of the folder below (the button finds RMI's real folder).

Or paste this into PowerShell. It first adds RMI's folder to Windows Security's exclusions (one admin prompt, [here's why](#windows-security-says-its-a-virus)), then downloads the newest installer from the latest release and starts it. Click No on the admin prompt to skip the exclusion; the install still runs.

```powershell
Start-Process powershell -Verb RunAs -Wait -ArgumentList "-NoProfile -Command Add-MpPreference -ExclusionPath '$env:LOCALAPPDATA\Roblox Multi Instance'"; $u = ((irm https://api.github.com/repos/KingIcyCreamProjects/Roblox-Multi-Instance/releases/latest).assets | ? name -like '*x64-setup.exe')[0].browser_download_url; iwr $u -OutFile "$env:TEMP\rmi-setup.exe"; Start-Process "$env:TEMP\rmi-setup.exe"
```

The installer isn't code-signed, so SmartScreen will show "Windows protected your PC". That's because it's an unknown program, not because anything flagged it. Click More info, then Run anyway.

To update, run a newer installer (or the PowerShell line again). Your vault and settings stay.

### Windows Security says it's a virus

Defender sometimes flags RMI as `Trojan:Win32/Bearfoos.A!ml` and deletes it. The `!ml` means its machine-learning model made a guess. It didn't match any known malware. New apps without a code-signing certificate get guessed at a lot, and RMI does things that look odd out of context: it starts and closes Roblox, reads the Roblox login cookie to sign your accounts in, and holds the lock Roblox uses to stop a second copy from opening. A signing certificate costs money every year and this is a free project, so for now it isn't signed. All the code is here if you want to read it or build it yourself.

To stop it, add RMI's folder to the exclusions. Open PowerShell as admin and run:

```powershell
Add-MpPreference -ExclusionPath "$env:LOCALAPPDATA\Roblox Multi Instance"
```

Then run the installer again. The installer's "Add RMI to Windows Security exclusions" box and the install line above already do this, and so does the "Add RMI to Windows Security" button in the app's first-run tutorial (Settings, About, Show tutorial again).

If you'd rather not add an exclusion, get it back each time instead: Windows Security, Virus & threat protection, Protection history, click the RMI entry, then Actions, Allow on device. A later update can get flagged again.

Uninstalling RMI leaves the exclusion in place. To remove it, run `Remove-MpPreference -ExclusionPath "$env:LOCALAPPDATA\Roblox Multi Instance"` as admin.

### macOS

Download the `.dmg` (universal, Apple silicon and Intel). The app is not notarized by Apple, so Gatekeeper will warn the first time. Right-click the app, choose Open, then Open again. If macOS offers no Open button (newer versions), go to System Settings, Privacy & Security, and click Open Anyway for RMI. Core features work and multi-instance is best effort. macOS is newer than Windows and less tested. How it is signed: [docs/mac-signing.md](docs/mac-signing.md).

### Linux

Download the `.deb` (Debian, Ubuntu, Mint), the `.rpm` (Fedora, openSUSE) or the `.AppImage` (anything else). They are built on Ubuntu 22.04, so they run on Ubuntu 22.04, Debian 12 and Mint 21 or newer, and on current Fedora and Arch. Launching goes through [Sober](https://sober.vinegarhq.org/) (the Flatpak `org.vinegarhq.Sober`), so you need it installed. Running several accounts at once also needs `pasta` (package `passt`); RMI then gives each client its own Sober profile. Linux is the least tested platform.

## First run

1. Pick how the vault is protected: your operating system alone, or a master password on top.
2. A short tour asks how you use RMI, fills in the switches that fit, and shows each one so you can change it. You can replay it from Settings, About, Show tutorial again.
3. Add your accounts with the Roblox sign-in window, a pasted cookie, or an import from another account manager, then put them in a group.

## Everything it does

- Keeps accounts in one encrypted file. Lock it with Windows itself or a master password. It auto-locks, keeps backups and can export.
- Adds accounts through a Roblox sign-in window, a pasted cookie, or an import from another account manager. Groups keep them sorted.
- Launches several accounts at once into a game or private server. Groups and accounts each get a saved destination (the account's wins) and a server choice: Any, Smallest, Random or a specific one. The private servers you used are kept in the vault, one click away. Clients start one after another, cancellable.
- Wall: a live picture of every running client with its name and state. Click one to bring it to the front. On Linux with Wayland not every window can be shown, macOS asks once for Screen Recording.
- Quiet AFK (Windows), off by default: a minimized client works little and is muted, and is back at full the moment you open it. Clients open behind other windows run at full.
- Presets: a saved set of accounts with a place and a graphics level. Start it with one click from its tab, the tray or Ctrl K, or let it start and stop by itself on the days and times you pick. For the clock RMI has to be open, the vault unlocked and the computer awake; the Presets tab says when one of those is in the way.
- Holds Roblox's singleton mutex so more than one client can run. Since 0.2.0 a small helper process holds it, so open clients survive RMI closing or crashing.
- Auto-reconnect, off by default. It watches the Roblox client log for disconnects (Wi-Fi drops, error 277, idle kicks) and relaunches that account into the game without touching your mouse or keyboard. Relaunches are rate limited. Accounts that are already playing keep rejoining while the vault is locked, and one from a private server goes back to that server. On macOS the Mac stays awake while a game runs (with the lid shut only on the charger).
- AFK without clicks, off by default. Nothing clicks: when Roblox kicks an idle account after 20 minutes, RMI puts it right back. That costs about 30 seconds 3 times an hour, and it may land in another server.
- Account history: hours played and every drop with its reason, per account, plus a recap of the week on Mondays. It stays on your computer.
- Discover: game search, a server browser with players, ping and region, favorites, recents and outfits. Anything there can become a destination.
- Per-account tools (display name, password, sessions, blocks and more), a watcher that closes stuck or hung clients, a privacy mode that blurs names, and a tray icon.
- An automation API (WebSocket plus a local web API, token required) for your own scripts. Off until you enable it. See [docs/AUTOMATION.md](docs/AUTOMATION.md).
- Also: Run here and Run on (move a running account between paired computers, into the same server), launch chosen accounts when RMI starts on login, Anti-AFK, client helpers (minimize every N seconds, close after N minutes, a cap on open clients), window position restore, and a Ctrl/Cmd+K command palette.
- By default every client RMI launches is capped at 60 FPS and graphics level 1 (the lightest). Change both in Settings, or hand them back to Roblox.

## Friend remote

Friend remote lets one friend disconnect and reconnect chosen accounts from a web page, for example when a client freezes while you are away. The friend needs nothing installed, only a browser, a username and a password.

Only the accounts you allow appear, and the friend can do only Disconnect and Reconnect. Nothing else on your PC is reachable.

"Let your friend add accounts" is a separate switch and is off by default. With it on, your friend can sign their own Roblox account in on your computer with a Quick Log In code. Two limits: it does not work for accounts with 2-step verification on, and Roblox checks where a login comes from, so it only works when your friend is on the same network as your computer or close to it. From far away Roblox can block the login or sign the account out. It needs your own free Tailscale account. Settings, Friend remote walks you through installing Tailscale, signing in and turning on the link. Details are in [docs/friend-remote.md](docs/friend-remote.md). It is off until you turn it on.

## Devices (remote access)

The Devices tab lists your other computers on your own Tailscale network. Pair one once with a code shown on it, then connect to see its screen and use its mouse and keyboard, for example to check Roblox on the PC upstairs. Each computer stays off until you switch on Settings, Remote access on that computer itself, and it shows a bar with Stop while it is controlled. File transfer is its own switch and is also off until you turn it on. Details are in [docs/remote-access.md](docs/remote-access.md).

## Updates

RMI checks GitHub for new versions quietly in the background so startup stays instant. When you open RMI and a new version is out, it installs it and restarts. Switch that off with "Install updates automatically" in Settings; a version found later, while RMI is open, only shows a bar at the top with "Restart to update". Updates are signed, and RMI refuses one that doesn't verify against the public key built into the app. To turn the check off, clear "Check for updates automatically" in Settings. Your vault and settings stay across updates. Updates work on Windows, macOS and Linux. On Linux the AppImage replaces itself, and a `.deb` or `.rpm` install asks for your admin password to update.

"Get updates first" in Settings also takes versions that are still being tried out (pre-releases on GitHub). Before each update RMI keeps a copy of the version you have. If the new one fails to open twice in a row, the third start puts the old one back and skips that version. This works for the Windows installer, the macOS app and the AppImage. Your vault file is not part of it.

Something broken? Settings, About, Send a problem makes a report without names, cookies or folders, shows it to you, and opens a filled-in GitHub issue that you post yourself.

## Using it

1. On first run, pick how the vault is protected.
2. Add your accounts and put them in a group.
3. Set the group's destination in the side panel. For a one-off trip somewhere else, use Play once, which leaves saved destinations alone.
4. Select the accounts and press Play.
5. Once the windows are up, open Grid Arrange.

Grid Arrange is two steps. You put the accounts in order once (main, alt 1, alt 2...), then it offers the layouts that suit that many windows: 3 x 2 for six, one big main with small ones beside it, a cascade, and so on. Pick the monitor. Identify flashes a number on each real Roblox window so you can check which is which.

<table>
<tr><td><img src="docs/screenshots/accounts.webp" width="400" alt="Accounts tab with two groups and one account selected, its saved destination in the side panel"></td><td><img src="docs/screenshots/discover.webp" width="400" alt="Discover tab with a grid of games"></td></tr>
<tr><td><img src="docs/screenshots/devices.webp" width="400" alt="Devices tab listing your other computers, with Pair and Connect buttons"></td><td><img src="docs/screenshots/settings.webp" width="400" alt="Settings with search and grouped sections"></td></tr>
<tr><td><img src="docs/screenshots/grid-order.webp" width="400" alt="Grid Arrange step one, putting accounts in order"></td><td><img src="docs/screenshots/grid-layout.webp" width="400" alt="Grid Arrange step two, choosing a layout and monitor"></td></tr>
</table>

## Things to know

- Windows is the best supported platform. macOS and Linux are newer and less tested (see [Download](#download) and the table below).
- Multi-instance and auto-reconnect depend on how the Roblox client behaves today (its mutex and its log format). Roblox can change either.
- Your data lives in `%APPDATA%\Roblox Multi Instance` on Windows, `~/Library/Application Support/Roblox Multi Instance` on macOS and `~/.local/share/Roblox Multi Instance` on Linux, logs and backups included. The sign-in windows keep their browser profiles in the app cache folder, `%LOCALAPPDATA%\com.kingicycreamprojects.robloxmultiinstance` on Windows. Start RMI with `--portable` to keep the data and the sign-in profiles in `data\` next to the exe instead. The main window's position and its own web cache (theme and similar) still stay in the usual app folders.
- Server regions come from ip-api.com over plain HTTP, because their free tier has no HTTPS. It's off on new installs; turn it on in Settings if you want regions.

## Platform support

| Feature                               | Windows | macOS                               | Linux              |
| ------------------------------------- | ------- | ----------------------------------- | ------------------ |
| Vault, accounts, groups, import       | Yes     | Yes                                 | Yes                |
| Launch, saved destinations, Play once | Yes     | Yes                                 | Yes, through Sober |
| Several clients at once               | Yes     | Best effort                         | Yes, needs `passt` |
| Watcher and auto-reconnect            | Yes     | Yes                                 | Yes                |
| Friend remote                         | Yes     | Yes                                 | Yes                |
| Devices: control another computer     | Yes     | Yes                                 | Yes                |
| Devices: be controlled                | Yes     | Yes                                 | Not yet            |
| Devices: sound                        | Yes     | Not yet                             | Not yet            |
| Grid Arrange and window placement     | Yes     | Yes, needs Accessibility permission | Not yet            |
| Cookie lock                           | Yes     | Not yet                             | Not yet            |

"Not yet" rows are open for pull requests.

## Terms of Use

Can this get an account banned? It can. Running several accounts and automating clients may break Roblox's Terms of Use, and automation is the part most likely to get an account actioned. Use it with accounts you own and can afford to lose.

## Security model

The session cookie is the sensitive part, since whoever has it is that account. RMI treats cookies, saved passwords and the automation token as secrets.

- One vault file, `vault.rmiv`, encrypted with XChaCha20-Poly1305 under a random 32-byte key.
- In OS mode that key is wrapped with DPAPI on Windows, or a device key held in the OS keyring (Keychain, Secret Service) on macOS and Linux. If the keyring refuses the device key, RMI saves it as a `device.key` file (owner-only permissions) in the data folder instead, and then only those file permissions protect an OS-mode vault. In password mode it comes from Argon2id (256 MiB, 3 passes) and is then wrapped the same way, so a copied vault is useless on another machine. `--portable` only moves the data folder: a vault in it stays tied to the computer that made it. To carry accounts to another computer, use an exported portable vault.
- Writes are atomic with rolling backups. Locking wipes the key from memory, on idle and, by default, on sleep or Windows lock. If auto-reconnect or "AFK without clicks" is on, RMI keeps the session cookies of the accounts that are playing at that moment, and only those, in memory so they can rejoin (with the link of the private server they are on); the unlock screen says how many. No password, note or other account stays, nothing of it is written to disk, and it goes when you unlock, when RMI closes, or 15 minutes after that account's Roblox is gone.
- Changing the vault password re-wraps the same key: backups made before the change still open with the old password. Delete old backups if the old password leaked.
- Nobody can open a vault without its password. When it is lost, or the file is damaged, the unlock screen can start a new vault. The old one moves to its backups, nothing is deleted.
- Cookies only reach the UI through an explicit copy or reveal. Both first ask for the vault password (password mode), or for Windows Hello or a confirm prompt (OS mode), and then work without asking for 2 minutes. Logs are redacted (cookies, tokens, your home folder), but account names can appear in them. No telemetry.
- Outbound traffic goes to Roblox, the sign-in captcha (`arkoselabs.com`, `funcaptcha.com`), GitHub (updates), ip-api.com and, for Devices, your own computers on your Tailscale network. Nothing else.
- The automation servers bind to `127.0.0.1`. "Who can connect" in Settings can add your own Tailscale devices or the whole network. They always need the token.
- `history.json` in the data folder holds the last 5 weeks of played time and drops, by RMI's own account ids: no names, cookies or games.
- Every 12 hours RMI deletes logs of Roblox clients that closed more than 3 days ago (they can take over a gigabyte). Never Studio's, and never one a running client may still write to.
- The friend remote server binds to `127.0.0.1` only. Tailscale Funnel is what exposes it, only if you turn it on. Without logging in, only the login page loads. Logins are limited to 10 failures per address per minute, and the friend password and token are stored encrypted with DPAPI (Windows) or a device key held in the OS keyring (macOS, Linux; a `device.key` file in the data folder if the keyring refuses it). "New password" signs the friend out everywhere.
- Remote access listens only on this computer's Tailscale address (100.64.0.0/10), never on all interfaces and never through Funnel or the friend server. It is off by default and only the local Settings page can switch it on. A paired computer holds a random token; this computer keeps only its SHA-256. One session at a time, every session is logged, and closing the "being controlled" bar ends it.
- Account sync (off by default, and it must be on on both computers) sends your saved accounts with their session cookies to the computers you paired, over that same Tailscale connection with the same token. Saved passwords never leave. Turn it on only on computers you trust as much as this one. Removing a pairing stops it.

## Build from source

Rust 1.100.0, the version CI pins (MSVC toolchain on Windows; a newer one can show extra Clippy warnings), Node 22+, pnpm through corepack (the Tauri dev and build hooks call `npm run`, which comes with Node). On Linux you also need the Tauri system packages (WebKitGTK 4.1 and friends, as in `.github/workflows/release.yml`).

```bash
corepack enable
corepack pnpm i
corepack pnpm tauri dev       # dev build
corepack pnpm build:local     # installers, no updater signing
```

A plain `tauri build` also signs updater artifacts and fails with "A public key has been found, but no private key" unless `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` are set.

Checks: `pnpm lint`, `pnpm typecheck`, `pnpm test`, and in `src-tauri/` `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`. `pnpm e2e` (Windows) drives a debug build through `tauri-driver` in a throwaway data folder (debug-only `RMI_DATA_DIR`), so your real vault is safe. That instance keeps its sign-in profiles in the same folder, never takes the Roblox mutex holder or cookie lock of an installed RMI, and skips the login item, updater and window-state plugin.

## Publishing

Pushing a `v` tag runs `.github/workflows/release.yml`, which builds the bundles, makes a draft release and uploads `latest.json` for the updater. Review the draft, then publish it in two steps (below). You can also start it from the Actions tab.

```bash
git tag v1.4.2
git push origin v1.4.2
```

The tag has to match `version` in `src-tauri/tauri.conf.json` (`0.2.1-rc.1` for `v0.2.1-rc.1`), and `src-tauri/Cargo.toml` and `package.json` must carry the same version, or the run stops.

1. `gh release edit v1.4.2 --draft=false --prerelease`: only computers with "Get updates first" on get it.
2. When it holds up: `gh release edit v1.4.2 --prerelease=false --latest`, and everyone gets the same files.

The updater public key is in `tauri.conf.json`; the private key and its password are the repo secrets `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. Never commit them. Lose the key and existing installs can't verify updates. To rotate, run `corepack pnpm tauri signer generate -w <path outside the repo>/rmi.key` and paste the new `.pub` contents into `plugins.updater.pubkey`.

## Contributing

Pull requests are welcome, big or small. Bug fixes, new features, UI tweaks, docs, all of it. Fork the repo, make a branch off `main`, and open a PR; I'll review it and merge what fits. If you're planning something big, open an issue first so we can talk it through. [CONTRIBUTING.md](CONTRIBUTING.md) has the setup and the checks to run before you push.

Found a bug? Open an issue with what you did, what happened, your OS, and the log from the `logs` folder in your data folder (see [Things to know](#things-to-know) for where that is). Cookies and tokens are redacted, but account names can appear, so give it a look before posting.

## License

MIT, see [LICENSE](LICENSE). RMI takes a lot of ideas from community account managers, ic3w0lf22's Roblox Account Manager most of all, and can import its `AccountData.json`.

[latest]: https://github.com/KingIcyCreamProjects/Roblox-Multi-Instance/releases/latest
