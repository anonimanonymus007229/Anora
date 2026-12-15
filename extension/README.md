# Anora Desktop Sign-in (browser extension)

Signs the Anora desktop app in to YouTube Music and Spotify with the
accounts this browser already uses. No developer client IDs, no passwords.

## Install

Anora › Settings › Account › **Show Folder** writes this folder out and opens it.

- **Chrome, Edge, Brave**: `chrome://extensions` → Developer mode → Load unpacked → pick the folder.
- **Firefox**: `about:debugging` → This Firefox → Load Temporary Add-on → `manifest.json`.

## Pair

It pairs by itself. While Anora is running, the extension asks it to pair
(on browser start, every minute while unpaired, or when you open the popup),
and Anora asks you: choose **Allow**. A refused or unanswered ask waits ten
minutes before asking again on its own; **Ask Anora to Pair** in the popup
asks right away.

The manual way still works: in Anora choose **Pair Extension**, **Copy
Code**, and paste it into the popup.

After that it keeps the app in step on its own: sign in,
out or switch accounts in the browser and Anora follows. It looks in every
half minute, and when Anora asks for the current login (on start, or when
YouTube stops accepting the app's copy) it sends it right away, so the app
never stays signed out while this browser is open. Each browser pairs once:
pairing another doesn't unpair the first. Signing out inside
Anora stops following until you choose **Use Browser Session**.

## What it sends, and where

Only to the Anora app on this computer (`http://127.0.0.1:43118`), only
after pairing, and only for the services left switched on in the popup:

- YouTube: the Cookie header `music.youtube.com` would send.
- Spotify: the `sp_dc` cookie.

The app keeps them in the OS keychain. The app's side of the bridge refuses
requests from web pages (by `Origin`) and from rebound host names (by `Host`),
and every hand-off must carry the key issued at pairing
(`crates/auth/src/bridge.rs`).
