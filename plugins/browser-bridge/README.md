# Codex Native Browser Bridge (Built-in MV3 Extension)

Minimal offline Manifest V3 bridge shipped inside the Codex Native binary.

## What it does

- Connects only to `ws://127.0.0.1:<local-port>/bridge` and sends the random bearer token in the first auth frame (never in the URL).
- Clicking the toolbar icon toggles authorization for the current tab and shows an `ON` badge.
- While authorized, the service worker attaches `chrome.debugger` to that single tab and relays CDP commands from Codex Native (`shared_cdp_backend()`), including live preview screenshots, DOM snapshots, clicks, and typing.
- No Node.js, npm, npx, or network access is required.

## Permission rationale

Chrome will show the `debugger` permission at install time because the extension uses
`chrome.debugger` to relay CDP commands. It only attaches to the single tab you explicitly
authorize by clicking the toolbar icon (badge `ON`); clicking `OFF` (or the Chrome infobar
Cancel action) detaches immediately. No other tab is debugged or exposed.

## Install

You normally do not load this folder manually. In Codex Native:
**Settings -> Browser Bridge** provides:

1. Chrome 144+ native remote debugging (zero plugin).
2. Dedicated persistent browser with this extension auto-loaded via `--load-extension`.
3. One-click offline release to `~/.codex-native/browser-bridge/`, opening `chrome://extensions/`,
   revealing the folder in Finder/Explorer, copying the path to the clipboard, and optionally
   auto-clicking Developer mode / Load unpacked with Accessibility permissions.

After installation, open the target tab and click the Codex Native Browser Bridge toolbar icon
until it shows **ON**, then use `bridge://local` as the CDP endpoint.
