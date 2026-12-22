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
