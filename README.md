# agar-io-bot-swarm — Agar.io feeder bot swarm

[![Release](https://img.shields.io/github/v/release/goosedevil/agar-io-bot-swarm)](https://github.com/goosedevil/agar-io-bot-swarm/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-single%20executable-orange.svg)](rust-worker/Cargo.toml)

**One arena URL in. A whole swarm out.**

[中文 README](README.zh-TW.md) · [Download](https://github.com/goosedevil/agar-io-bot-swarm/releases) · [License](LICENSE)

agar-io-bot-swarm is a free, open-source Agar.io feeder bot swarm written in Rust, with autofeed built in. Paste the WebSocket URL of the arena you are playing in, pick a bot count, and a fleet of autonomous bots joins the same arena, grows on its own, and feeds you mass. No Node.js, no headless Chrome, no relay server. One Windows executable with a built-in local dashboard.

## Why agar-io-bot-swarm

- **Single executable.** The dashboard, the bot brains, and the game protocol all live in one Rust binary. Download, extract, run.
- **Bots that play, not just follow.** Each bot runs a full decision loop with threat prediction, food routing, split hunting, virus play, and escape behavior.
- **Two ways to get fed.** **Eject on sight** bursts mass at you when you are in range. **Ram on sight** swims straight into you and lets you eat the bot whole.
- **Live local dashboard.** Watch the map, follow any bot, switch feed modes, and start or stop the swarm from your browser at `127.0.0.1:8787`.
- **It keeps itself alive.** Interrupted connections reconnect with backoff, dead bots respawn, and a run started from the dashboard runs until you stop it.
- **Arena finder included.** The bundled Tampermonkey script shows your arena WebSocket URL in the page, ready to copy.

## Quick start

1. Download the Windows x64 zip from [Releases](https://github.com/goosedevil/agar-io-bot-swarm/releases), extract it, and run `agar-io-bot-swarm.exe`.
2. Paste [Agar.io WS URL Viewer](agario-ws-viewer.user.js) into a new Tampermonkey script, reload Agar.io, and join an arena.
3. Click the `OPEN` arena socket in the viewer panel to copy its URL.
4. Open the [local dashboard](http://127.0.0.1:8787/), paste the URL, set the bot count (up to 256), and click **Start**.
5. Set your in-game nickname to `agar-bot-swarm`, or change the feed target to your exact nickname. Feeding only works when the names match character for character.

> [!WARNING]
> Bots may violate Agar.io's terms of service and can get your account or IP rate-limited or banned. Read [Before you run it](#before-you-run-it) first.

## How it works

```mermaid
flowchart LR
    A[Your Agar.io tab] -->|WS URL Viewer copies arena URL| B[Local dashboard]
    B -->|Start| C[Rust swarm]
    C -->|one WebSocket per bot| D[Same arena]
    D -->|eject or ram| A
```

Each bot holds its own game connection and decides for itself where to go, what to eat, when to split, and when to run. The dashboard only starts, stops, and observes them.

Bots are named `bot-swarm` by default. If several sockets are `OPEN` in the viewer, the arena connection is usually the one that opened when you joined the arena. Chat, analytics, and other page connections can also appear, so check the open time and avoid copying a socket that was already open before you joined. Click **Stop** to stop the bots, then close the console window to exit the program.

## Before you run it

- Bots may violate Agar.io's terms of service. Your account, nickname, or IP address may be rate-limited or banned. Use it at your own risk, and keep the bot count reasonable.
- The release executable is not code-signed, so Windows SmartScreen or antivirus software may warn about it. Verify the download against the `.sha256` checksum file published with the release before running it. The zip also contains `LICENSE` and `THIRD_PARTY_NOTICES.md`.
- Do not share arena WebSocket URLs. They can identify your session and let others join or interfere with your arena.
- The dashboard is meant for this computer only. Keep it on `127.0.0.1` and do not port-forward or otherwise expose it to your LAN or the internet.

### WS URL Viewer notes

- The userscript is versioned independently from the executable. Viewer 1.0.3 works with executable 1.0.0. The script only finds and copies WebSocket URLs, and the executable does not check its version.
- The script is detectable by the page. It replaces `window.WebSocket`, adds a visible panel to the DOM, and sets an installation flag. It does not try to hide.
- It only sees WebSockets created in the top frame or same-origin child frames of `agar.io` and `www.agar.io` after it loads. Sockets created in a Worker, SharedWorker, ServiceWorker, cross-origin iframe, or another subdomain are not captured.
- If no `OPEN` socket appears, confirm the script is enabled in Tampermonkey, reload the page after installing it, join an arena, and check the panel was not closed with its **Close** button (use the **WS URLs** button to reopen it). If it still shows nothing, the game socket may be created in a Worker or cross-origin frame. In that case use the browser DevTools Network panel and filter for WebSocket connections instead.

## Build

Prerequisites on Windows:

- Rust stable, installed with [rustup](https://rustup.rs/)
- Visual Studio Build Tools with the "Desktop development with C++" workload, which provides the MSVC linker
- The Windows SDK, installed with the Build Tools or Visual Studio
- The MSVC target, installed with `rustup target add x86_64-pc-windows-msvc`

```powershell
rustup target add x86_64-pc-windows-msvc
cargo build --release --locked --target x86_64-pc-windows-msvc --manifest-path rust-worker/Cargo.toml
.\rust-worker\target\x86_64-pc-windows-msvc\release\agar-io-bot-swarm.exe
```

## License

MIT. See [LICENSE](LICENSE) for the project and Apostolique notices, and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for Rust dependency licenses.
