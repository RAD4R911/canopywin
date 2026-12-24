# CanopyWin

A Dynamic Island for Windows, written natively in Rust. It's one small process with no Electron, no GPU use (it renders in software and only when something changes) and no PowerShell helpers.

## Features
- Now playing with album art, seeking and controls; volume and brightness pop-ups; Caps Lock, Num Lock and keyboard layout
- Calls (including Discord), mic, camera and screen-share in use; timer, stopwatch, downloads
- Notifications and incoming calls; Bluetooth battery; Wi-Fi, VPN, Do Not Disturb, USB drives, clipboard and battery alerts
- Music widget (Ctrl+Alt+E); hides in full-screen apps; one island per monitor; 26 languages
- **Claude Code**: a live working, waiting or finished status for each session; banners when Claude finishes or needs permission; a chat view with session tabs; and replying from the island
- **Discord Rich Presence**: shows "Playing CanopyWin" with the game you are playing, your Claude Code and Codex / ChatGPT status, usage stats and current song (toggle in the tray menu: "Show CanopyWin on Discord"; choose Claude, Codex or both under Settings > Discord)
- **Standalone Discord cards** (no CanopyWin needed): `ClawdRPC.exe` (Claude Code), `CodexRPC.exe` (Codex / ChatGPT) `ClaudeCodexRPC.exe` (both, Claude first) and `CodexClaudeRPC.exe` (both, Codex first). Starting one replaces the other, and CanopyWin leaves the card to it

## Build
```
cargo build --release
```
The binary is at `target/release/CanopyWin.exe`.

## Claude Code hooks
Add the following hooks to `~/.claude/settings.json` (`UserPromptSubmit`, `PreToolUse`, `PostToolUse`, `Notification`, `Stop`, `SessionEnd`):
```json
{ "type": "command", "command": "\"C:/path/to/CanopyWin.exe\" --hook", "timeout": 5 }
```
Live busy and idle status works without hooks. It comes from `~/.claude/sessions`.

## Full-screen music view

`Ctrl+Alt+M` (change it in Settings > Music view) covers the screen with the current album art, a carousel of recent covers, synced lyrics, a clock and controls.

- Space: play / pause, Left / Right: previous / next, L: lyrics, mouse wheel: volume, Esc: close.
- Lyrics come from lrclib.net. Only the title and artist are sent, only while the view is open and "Synced lyrics" is on.
- Drawn on the graphics card, and only while it is open. The island itself stays software-rendered.
- `CanopyWin.exe --np-shot <folder> [covers...]` draws sample frames to PNG files without opening a window.

### Recently played and up next

The covers on the left were played before, the ones on the right come next. Windows does not share a player's queue, so the right side needs a small script in the Spotify desktop app (other players leave it empty):

```
powershell -ExecutionPolicy Bypass -File tools\spotify-queue\install.ps1
```

- It adds one script to Spotify's `Apps\xpui.spa` and restarts Spotify. `-Remove` takes it out again. Run it again after a Spotify update.
- The script posts the current and next 5 songs to `127.0.0.1:47873`. CanopyWin only listens on this PC, only to Spotify's page, and loads covers only from `i.scdn.co`.

### Replace Win+L

Win+L opens the music view on the main screen (other screens go black), and so does putting the PC to sleep; a click or typing brings up the password box.

- Windows only gives up Win+L while the user policy `DisableLockWorkstation` is 1. CanopyWin sets it while the option is on and lifts it to lock. `--lock-setup` (elevated, once) lets the user set values in `HKCU\...\Policies\System`.
- Until the real lock the PC is covered, not locked.
- `--lock-guard` is a helper process: if CanopyWin dies it gives Win+L back, and locks if the view was up.
- Debug builds: `--lock-dry` does everything except the real lock.
- It opens with the Windows password: what is typed is checked by Windows itself (`LogonUser`) and wiped, never stored. 5 wrong tries, a second Win+L, lost focus, the screen turning off or a crash go to the real lock.
- A Windows Hello PIN can't be checked by other programs: use "Use Windows sign-in" for that.
