# Codex Native Chrome Session Bridge Extension

Local Manifest V3 helper extension for inspecting your logged-in Chrome tabs and checking local Chrome DevTools Protocol (CDP) availability (`http://127.0.0.1:9222`).

## Install Unpacked Extension

1. Open `chrome://extensions` in Chrome / Chromium / Edge.
2. Enable **Developer mode**.
3. Click **Load unpacked** and select this directory (`plugins/chrome-session-bridge`).

## Connect Logged-In Browser Profile

In **Codex Native -> Settings -> Agent Capabilities -> Chrome Logged-In Session Bridge (CDP)**:
- Click **Launch Chrome (:9222)** to open a persistent profile (`~/.codex-native/chrome-bridge-profile`) with remote debugging enabled on localhost, or
- Launch your Chrome with `--remote-debugging-port=9222` and paste `http://127.0.0.1:9222` in the CDP URL field.
