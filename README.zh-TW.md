# agar-io-bot-swarm — Agar.io 供養 Bot 群組

[![Release](https://img.shields.io/github/v/release/goosedevil/agar-io-bot-swarm)](https://github.com/goosedevil/agar-io-bot-swarm/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-single%20executable-orange.svg)](rust-worker/Cargo.toml)

**貼上一個對局網址，換一整群 Bot。**

[English README](README.md) · [下載](https://github.com/goosedevil/agar-io-bot-swarm/releases) · [授權](LICENSE)

agar-io-bot-swarm 是免費開源的 Agar.io 供養 Bot 群組工具，用 Rust 編寫，內建自動供養。貼上你正在玩的對局 WebSocket 網址，選好 Bot 數量，一整群會自主行動的 Bot 就會加入同一個對局，自己成長，再把質量餵給你。不需要 Node.js，不需要 headless Chrome，也不需要中繼伺服器。一個 Windows 執行檔，內建本機控制台。

## 為什麼用 agar-io-bot-swarm

- **單一執行檔。** 控制台、Bot 決策與遊戲協定都在同一個 Rust binary 裡。下載、解壓、啟動，就這樣。
- **Bot 會自己玩，不是只會跟隨。** 每隻 Bot 都有完整的決策迴圈，包含威脅預測、食物路線、分裂獵食、病毒戰術與逃生行為。
- **兩種供養方式。** **Eject on sight** 在你進入射程時連噴質量給你。**Ram on sight** 直接游向你，讓你把整隻 Bot 吃掉。
- **即時本機控制台。** 在瀏覽器開啟 `127.0.0.1:8787` 就能看地圖、追蹤任一隻 Bot、切換供養模式、啟停整個群組。
- **自己維持運作。** 連線中斷會退避重連，Bot 死亡會自動重生，從控制台啟動的群組會一直跑到你按 Stop。
- **附對局網址查看器。** 內附的 Tampermonkey 腳本會在頁面上顯示對局 WebSocket 網址，點一下就能複製。

## 快速開始

1. 從 [Releases](https://github.com/goosedevil/agar-io-bot-swarm/releases) 下載 Windows x64 zip，解壓後啟動 `agar-io-bot-swarm.exe`。
2. 將 [Agar.io WS URL Viewer](agario-ws-viewer.user.js) 貼進新的 Tampermonkey 腳本，重新載入 Agar.io 並加入對局。
3. 點查看器面板中狀態為 `OPEN` 的對局連線，複製它的網址。
4. 開啟[本機控制台](http://127.0.0.1:8787/)，貼上網址，設定 Bot 數量（上限 256），按 **Start**。
5. 把遊戲暱稱改成 `agar-bot-swarm`，或把供養目標改成你暱稱的確切寫法。供養只在名稱逐字完全一致時才會運作。

> [!WARNING]
> 使用 Bot 可能違反 Agar.io 服務條款，帳號或 IP 可能被限流或封鎖。請先看[使用前警告](#使用前警告)。

## 運作方式

```mermaid
flowchart LR
    A[你的 Agar.io 分頁] -->|WS URL Viewer 複製對局網址| B[本機控制台]
    B -->|Start| C[Rust Bot 群組]
    C -->|每隻 Bot 一條 WebSocket| D[同一個對局]
    D -->|噴質量或衝撞供養| A
```

每隻 Bot 都有自己的遊戲連線，自己決定去哪、吃什麼、何時分裂、何時逃跑。控制台只負責啟動、停止與觀察。

Bot 預設暱稱是 `bot-swarm`。若查看器同時有多條 OPEN 連線，對局連線通常是加入對局當下才開啟的那條。聊天、分析等頁面連線也會出現，請對照開啟時間，不要複製加入對局前就已存在的連線。按 **Stop** 停止 Bot，再關閉主控台視窗即可結束程式。

## 使用前警告

- 使用 Bot 可能違反 Agar.io 服務條款，帳號、暱稱或 IP 可能被限流或封鎖。請自行承擔風險，Bot 數量也不要開得太誇張。
- Release 執行檔沒有程式碼簽章，Windows SmartScreen 或防毒軟體可能跳警告。執行前請先用 Release 附的 `.sha256` 檔核對下載內容。zip 內同時附 `LICENSE` 與 `THIRD_PARTY_NOTICES.md`。
- 不要分享對局 WebSocket 網址。它可能洩漏你的 session 資訊，也可能讓別人加入或干擾你的對局。
- 控制台只供這台電腦使用。請保持在 `127.0.0.1`，不要做 port forwarding，也不要暴露到區網或網際網路。

### WS URL Viewer 注意事項

- Tampermonkey 腳本與執行檔分開編版號。Viewer 1.0.3 可搭配執行檔 1.0.0 使用。腳本只負責找與複製 WebSocket 網址，執行檔不會檢查它的版本。
- 腳本可被頁面偵測。它會替換 `window.WebSocket`、在 DOM 加上可見面板，並設定安裝旗標，沒有做隱藏。
- 它只看得到腳本載入後，在 `agar.io` 與 `www.agar.io` 的主 frame 或同 origin 子 frame 建立的 WebSocket。Worker、SharedWorker、ServiceWorker、跨 origin iframe 或其他子網域建立的連線抓不到。
- 若面板沒有 OPEN 連線，請確認 Tampermonkey 已啟用腳本、安裝後有重新載入頁面、已加入對局，並確認面板沒有被 **Close** 關掉，可用 **WS URLs** 按鈕重新開啟。若仍是空白，遊戲連線可能建立在 Worker 或跨 origin frame，這時請改用瀏覽器 DevTools 的 Network 分頁篩選 WebSocket 連線。

## 編譯

Windows 前置條件：

- Rust stable，用 [rustup](https://rustup.rs/) 安裝
- Visual Studio Build Tools，含「使用 C++ 的桌面開發」工作負載，提供 MSVC linker
- Windows SDK，隨 Build Tools 或 Visual Studio 安裝
- MSVC target，用 `rustup target add x86_64-pc-windows-msvc` 安裝

```powershell
rustup target add x86_64-pc-windows-msvc
cargo build --release --locked --target x86_64-pc-windows-msvc --manifest-path rust-worker/Cargo.toml
.\rust-worker\target\x86_64-pc-windows-msvc\release\agar-io-bot-swarm.exe
```

## 授權

MIT。專案與 Apostolique 的 notice 見 [LICENSE](LICENSE)，Rust dependencies 的授權見 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。
