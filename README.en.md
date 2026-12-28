# Fraqon

[![CI](https://github.com/BinMist/fraqon/actions/workflows/ci.yml/badge.svg)](https://github.com/BinMist/fraqon/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

[简体中文](README.md) · **English**

![Fraqon overlay: drag out a region, loupe for pixel-precise edges, annotation toolbar at the bottom](docs/assets/readme/overlay.png)

**A screenshot tool for macOS, drawn by hand in pure Rust + Skia — no WebView, no Electron.**
Capture, annotate, pin, OCR, scrolling capture, recording and clipboard history all live in one binary that ships as a 3.2 MB download.

Requires macOS 14+ on Apple Silicon. The app is signed with a stable Apple Development certificate but **not notarized**, so on first launch use Finder → right click → "Open".

## What it does

| Capability | In one line |
| --- | --- |
| Capture | Region / window / multi-window / delay / fixed region; `⌥2` replays the last region |
| Annotate | Rectangle, ellipse, arrow, pen, highlighter, mosaic, re-editable text, numbered steps, loupe |
| Scrolling capture | The region stays fixed; only the content inside scrolls, stitched into one long image |
| Pin | `⌥S` pins the shot on screen; drag, resize, fade it, and cascading pins never overlap |
| OCR / translate | On-device Vision; the result window supports repeat recognition and reuses a fixed region |
| Recording | Region recording, pause, microphone, camera bubble, click highlight |
| Color picker | Screen color pick, eight format templates, multiple color spaces |
| Clipboard history | Mixed text/image history, pinning, write back to the system clipboard |

![Annotation toolbar: rectangle, ellipse, text, arrow, pen, highlighter, mosaic, loupe, step number, undo, drag, export, pin, OCR, confirm, cancel](docs/assets/readme/toolbar.png)

## Install

**Option 1 — Homebrew (recommended)**

```bash
brew trust binmist/fraqon                      # Homebrew 5 requires trusting third-party taps
brew install --cask binmist/fraqon/fraqon
```

The cask strips the quarantine attribute for you, so the app opens without the right-click dance. Update with `brew upgrade --cask fraqon`.

**Option 2 — manual**

1. Download `Fraqon-<version>-arm64.dmg`, open it, and drag Fraqon into "Applications"
2. First launch: right click Fraqon in Finder → "Open" (not notarized, a plain double click is blocked once)
3. Grant "Screen Recording" and "Accessibility", then press `⌥A` to capture

Default hotkeys: `⌥A` region, `⌥Q` window, `⌥O` OCR, `⌥S` pin, `⌥W` record, `⌥F` pin library. Everything is rebindable in Settings.

## Why write another one

The alternatives are either closed-source and paid, or Electron/WebView shells whose first overlay frame and input latency are both dragged down. Fraqon draws its overlay itself with Skia into a `CALayer` (see [ADR 0001](docs/adr/0001-rust-skia-cross-platform.md)): full-screen first frame median 33–52 ms, p95 53–78 ms, warm wake-up 25.9 ms. Numbers and methodology are in [`docs/BENCH.md`](docs/BENCH.md).

![Preferences • Effects: device shell, panel material, shadow, corner radius, with a live result preview](docs/assets/readme/settings-effects.png)

## Open source & distribution

- Primary repo: [github.com/BinMist/fraqon](https://github.com/BinMist/fraqon) (MIT)
- Mirror in mainland China: [gitee.com/binsail/fraqon](https://gitee.com/binsail/fraqon)
- Issues / PRs welcome; build steps are below

## Download

There is no separate website: builds are published to GitHub Releases and Gitee Releases with byte-identical artifacts (compare the `.sha256` files).

- GitHub releases: [github.com/BinMist/fraqon/releases](https://github.com/BinMist/fraqon/releases) (recommended outside mainland China)
- Gitee releases: [gitee.com/binsail/fraqon/releases](https://gitee.com/binsail/fraqon/releases) (recommended inside mainland China; the auto-update manifest lives there too)
- New install: `Fraqon-<version>-arm64.dmg`, drag Fraqon into "Applications"
- Auto-update payload: `Fraqon-<version>-arm64.zip`
- Update manifest: [updates.json](https://gitee.com/binsail/fraqon/raw/main/updates.json)
- Release procedure: [docs/RELEASE.md](docs/RELEASE.md)

**V1 is macOS only.** Windows is planned for V2, but the layering already keeps that door open (business crates contain no `cfg(target_os)`), so V2 means adding platform implementations, not a rewrite.

## Status

The macOS feature surface of V1 is complete: capture, annotate, pin, OCR, translate, scrolling capture, recording, clipboard history, clothesline, sticky notes, global search, command palette and a plugin market. Builds are distributed through Gitee Releases and the update check reads `updates.json` from the repo.

Key performance findings:

- Warm overlay wake-up 25.9 ms (empty window); Skia full-screen overlay first frame median 33–52 ms, p95 53–78 ms
- `winit` IME pre-edit works in self-drawn text fields; `tao` does not ([`docs/PLAN.md`](docs/PLAN.md) §3.4)
- ScreenCaptureKit single frame, full 2x screen: median 83.9 ms, p95 97.9 ms — **the original 40 ms target does not hold**, replaced by "first frame interactive without waiting for capture + frame ready ≤ 100 ms", see [`docs/BENCH.md`](docs/BENCH.md) and [`PLAN.md`](docs/PLAN.md) §3.5

**System requirement: macOS 14+** (`SCScreenshotManager`).

During development always run the `.app` bundle: running `target/release/fraqon-app` directly makes TCC (screen recording) accounting unreliable, which shows up as the phantom failure "preflight returns true but frames are denied".

## Quick start

```bash
cargo test --workspace          # unit tests
./scripts/bundle.sh && ./dist/Fraqon.app/Contents/MacOS/fraqon-app   # capture loop (Esc to quit, R for one more frame)
cargo run --release -p fraqon-app --example overlay_probe  # first-frame probe
cargo run --release -p fraqon-app --example softbuffer_probe  # minimal window-present probe
cargo run -p fraqon-ime-probe                      # IME probe, type pinyin, Esc to quit
cargo run --release -p fraqon-capture-mac --example capture_probe      # capture probe (SCK)
cargo run --release -p fraqon-capture-mac --example legacy_cg_probe    # capture reference (legacy CG API)
```

## Building from source

You need macOS 14+ (Apple Silicon), Xcode Command Line Tools and Rust 1.90+ (pinned in `rust-toolchain.toml`; rustup switches automatically).

```bash
git clone https://github.com/BinMist/fraqon.git
cd fraqon
./scripts/bundle.sh          # build the binary + Swift helpers, produce dist/Fraqon.app
open dist/Fraqon.app
```

The first build downloads the prebuilt Skia package (`skia-safe`), so `release-assets.githubusercontent.com` must be reachable; use a proxy if it is not.

**Every build and test must be `--release`**: without it Skia is compiled from source, which takes 10+ minutes and tends to fail inside the SSL context.

```bash
cargo test --release --workspace
```

## Layout

| Directory | Responsibility |
|---|---|
| `crates/fraqon-core` | Coordinate spaces, selection state machine. No dependencies, no platform code, fully unit-testable |
| `crates/fraqon-capture` | Capture abstraction; platform implementations injected via traits |
| `crates/fraqon-capture-mac` | ScreenCaptureKit implementation |
| `crates/fraqon-capture-win` | Windows.Graphics.Capture implementation |
| `crates/fraqon-platform` | Hotkeys, tray, clipboard, permissions. The only public crate allowed to use `cfg(target_os)` |
| `crates/fraqon-ui` | Design tokens and self-drawn controls |
| `crates/fraqon-overlay` | Overlay: selection, crosshair, loupe, annotation |
| `crates/fraqon-pin` | Pinned-image windows |
| `crates/fraqon-app` | Assembly and lifecycle |

## Docs

- [Plan](docs/PLAN.md) (Chinese)
- [Feature matrix and schedule](docs/FEATURES.md) (Chinese)
- [Benchmarks](docs/BENCH.md)
- [Reference implementations](docs/REFERENCES.md) (Chinese)
- [Architecture decision 0001](docs/adr/0001-rust-skia-cross-platform.md)

## License

MIT, see [LICENSE](LICENSE). The Swift helpers in the repo (OCR, translation, recording, capture, camera) are distributed under MIT as well; they call system frameworks and bundle no third-party binaries.
