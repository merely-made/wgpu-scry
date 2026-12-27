# Backend parity and stability plan

**Status (2026-12-27): in progress.** Windows callback ordering verified. D4's
release is out: scrying 0.9.0, with welding 0.16.0. D3's key codes are not
started.

## Goal

Make dependency resolution registry-only and bounded, align the crate workspace
on wgpu 30, give a newcomer a working rendered-page path, and replace every
unresolved parity-matrix cell with a tested result. Put macOS capture permission
and overlay behavior first in public guidance, record actual Intel capture
behavior, state WPE limits before its setup steps, and run a ten-minute resource
stability gate for every backend.

## Decisions

- **D1. Windows event delivery (Mark, 2026-12-12).** “Fix the shared queue in wgpu-scry and test that both readers see each event once, in order.” This refines the ordered event contract. Turnstone's configured download directory and transfer projection are host policy; see `turnstone/design_docs/2026-11-02_user_agent_taxonomy_plan.md`, D12 and D15.
  Links: area browser events · summary one Windows callback FIFO for ordered and compatibility readers
- **D2. Two names move to Weld's (Mark, 2026-12-16).** New. Mark accepted
  `NavigationEvent::AddressChanged` for `SourceChanged` and
  `DownloadProgress.bytes_received` for `bytes_written`, in the next breaking
  release. Every other shared name follows Scry; see
  `wgpu-weld/design_docs/2026-11-01_producer_gates_plan.md`, D8.
  Links: area public API · summary AddressChanged and bytes_received replace SourceChanged and bytes_written in the next breaking release
- **D3. Key codes are Windows ones (Mark, 2026-12-23).** New. Asked whether
  `KeyboardInput.virtual_key_code` is a hardware code or a Windows one:
  "Windows key codes", which each Linux backend translates.
  Links: area browser events · summary virtual_key_code is a Windows key code, and each Linux backend translates it
- **D4. The two renames land now (Mark, 2026-12-23).** Refines D2,
  which held them for the next breaking release. Asked
  whether to land them or keep holding: "Now", by releasing scrying 0.9 and a
  new welding and moving Inker, wgpu-cue and Turnstone the same day.
  Links: area public API · summary scrying 0.9 and a new welding carry the renames, and their three consumers move the same day

## Phases and done-conditions

### Windows callback ordering

- Replay the same callback sequence through each polling API separately.
  Ordered events retain cross-kind order; compatibility readers retain
  per-kind order. Draining leaves no duplicate event or idle mirror backlog.
- On WebView2, right-click an ordinary link with initial settings and after
  navigating with default menus suppressed. Each click produces one target.
  A virtual-host attachment reports its actual destination, final progress
  and completion in order, writes the expected bytes and leaves its source
  page able to reply. Preserve cancellation and interruption as distinct results.

### Key codes

WPE passes the value on as a hardware code with no keysym
(`scrying/src/wpe_producer/input.rs:96`). WebKitGTK 4.1 uses it as the hardware
code and, when there is no character, as the keysym too
(`scrying/src/webkitgtk_producer/input_native.rs:173`, `:301`). The key events
that WebKitGTK 6 synthesizes in JavaScript already treat it as `keyCode`.

- WPE and WebKitGTK 4.1 turn the Windows code into a keysym and a hardware
  code. A printable key takes its keysym from its character.
- A page on each of them receives Enter, Backspace, Tab, an arrow and Ctrl with
  a letter with the right `key` and `code`, shown by a test.
- WKWebView gets the value as an AppKit key code
  (`scrying/src/wkwebview_producer/trait_impl.rs:515`), which a Windows code is
  not. The question to Mark named Linux only; macOS needs the same translation
  for the field to mean one thing.

### scrying 0.9

- `AddressChanged` and `bytes_received` are on `main` here and Weld's half on
  `main` there, both from their `scry-names` branches. The 20 uncommitted files
  in this repository's `scry-names` worktree hold formatting only.
- scrying 0.9 and a new welding are on crates.io. Inker, wgpu-cue and
  Turnstone, which bound `scrying` below 0.9 and `welding` to 0.15, build
  against them.
- The two branches and their worktrees are gone.


### Dependency and newcomer path

- Every direct dependency uses a capped version requirement; no dependency has
  a Git source. `grafting` resolves from crates.io.
- Workspace demos/default resolution use wgpu 30; Scry keeps its supported
  wgpu 28 and 29 opt-in rows, and the demo README path reaches a visible page.
- A fresh registry consumer validates the released crate shape without a Git
  dependency.

### Backend parity

- Every cell in `docs/parity-matrix.md` is ✔, ⚠, or ✘, with a reproducible test
  or an explicit assertion for each outcome; no `?` remains.
- WebKitGTK 6 input's `isTrusted` and gesture limitations are prominent and its
  supported input path is runtime-tested.
- WPE resize, touch, overlay, and process-lifetime constraints appear before
  deployment instructions.
- WKWebView documentation states at the top that native overlay is the default
  and live ScreenCaptureKit frames require Screen Recording permission.
- Intel Mac capture has a current, hardware-specific pass/fail result with the
  failing or passing cadence measured on the same gate as Apple Silicon.

### Stability

- Each backend has a repeatable ten-minute producer/frame stress command with
  bounded counters for live resources, acquired/released frames, and failures.
- Windows ten-minute run is executed locally. macOS Intel/Apple Silicon and
  Linux native runs are recorded by the coordinator with host and backend
  details.
- A dated plan receipt records exact commands, hardware, duration, counts, and
  outcome. Local captures remain under `Code/testing/wgpu-scry/`.

## Findings

- 2026-12-12: In `scrying/src/webview2_composition_producer/`, downloads,
  authentication, native context menus and accelerator keys wrote only to
  the navigation mirror. Removing the first matching event from a different
  queue could discard a later callback. `callbacks.rs` now stores events once.
- 2026-12-12: A trusted right-click reached both `browser.rs`'s document
  bridge and WebView2. The bridge now covers synthetic events. Switching
  off native requests also lost trusted menu events after a new navigation.
  `settings.rs` instead controls suppression through the callback's
  `SetHandled` decision.

### 2026-12-04

- The checkout was clean on `main`; it has no repo-level agent instructions.
- `scrying/Cargo.toml` has `grafting` from the `wgpu-graft` Git branch while
  declaring registry version `0.6.2`.
- The parity matrix had unresolved cells in touch, IME, find/PDF, profile, and
  process recovery. Public capability responses now answer those rows; separate
  native DOM/storage/capture checks remain identified below.
- `WkWebViewProducer` begins in native child overlay mode and only starts
  ScreenCaptureKit after an explicit call. The macOS demo's capture test is
  permission-gated and ordinary suite excludes it.
- README and WPE deployment docs already describe limits, but not up front.
- Mark ruled to keep the established `wgpu-28` and `wgpu-29` library rows
  while workspace demos/default resolution stay on wgpu 30. Scry's tested
  wgpu-31 source delta is retained outside the manifest until Graft publishes
  a registry release with its matching row.

## Progress

- 2026-12-04: Assessment completed; baseline native commands sent to the
  coordinator. Implementation and native qualification are underway.
- 2026-12-04: Switched `grafting` to crates.io, moved macOS overlay/permission
  and WPE constraints to public front matter, added feature-capability answers,
  and built sustained producer/frame stress modes. Linux profile modes now
  exercise separate persistent stores, cross-store separation, and store
  survival after producer recreation, but still need native execution.
- 2026-12-04: Windows WebView2 stress completed: 3,272 acquired frames over
  600,017 ms, exit 0, seven visible processes, no access-denied samples.
  Minute-2 versus final-minute median changes: +3,213,312 private bytes,
  +9,029,632 RSS bytes, and −60 handles. This is a measured trend, not a
  general leak-free claim. See the plan receipt.
- 2026-12-04: Apple Silicon ScreenCaptureKit stress completed: 34,486 frames
  over 600,013 ms; sampler exit 0. Observable-tree RSS fell 1,179,648 bytes
  between after-warmup and last-minute medians; fds remained at 16. See receipt.
- 2026-12-04: The opt-in Scry wgpu-31 source compiled on Windows against local
  Graft 0.6.3 and wgpu 31.0.1 using a command-only Cargo patch. The tested
  delta is saved outside the published manifest; registry resolution remains
  on the healthy wgpu-28/29/30 rows until Graft's registry release.
  The patch and apply instructions are at
  `Code/testing/wgpu-scry/wgpu-31-opt-in.patch`.
- Remaining native qualification: Fedora WPE ten-minute stress, WebKitGTK 6
  input, and Intel Mac SCK. Prior Intel hardware evidence shows very low
  completed-frame cadence at one large resize, so current hardware results
  must precede any threshold change. Windows WebView2 native touch reports
  Partial: a headed public-API probe received pointerup only, with a mismatched
  ID and no pointerdown. Its trusted mouse and keyboard DOM checks pass.
- 2026-12-05: GTK 4.1, GTK 6.0, and WPE Linux stress each completed 600 seconds
  with continued frame progress; GTK 3/6 producer profile isolation and
  persistence passed. GTK 3 input produced trusted DOM effects; GTK 6 input
  produced the documented untrusted JS-synthesized effects. WPE limits were
  read from its native capability response.
- 2026-12-05: Windows headed probes confirmed the Partial touch result and
  passed trusted SendMouseInput move/wheel DOM effects plus keyboard input.
- 2026-12-12: Windows callbacks now share the ordered stream with filtered
  legacy readers. Added a native ordered menu, transfer and source-page
  probe alongside the legacy probes.
- 2026-12-27: scrying 0.9.0 and welding 0.16.0 are on crates.io (D4). Inker,
  wgpu-cue and Turnstone build against them, and the `scry-names` branches and
  worktrees are gone.
