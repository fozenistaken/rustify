# Rustify

A small, fast desktop client for Spotify on Windows and macOS. It is one native program written in Rust, with no
browser inside. You need Spotify Premium.

![A cover flies into the page header](docs/media/hero.gif)

| | |
|---|---|
| ![Panels fold and the grid reflows](docs/media/folds.gif) | ![Now playing, queue and recent tabs](docs/media/tabs.gif) |
| ![Search](docs/media/search.gif) | ![Devices and likes](docs/media/devices.gif) |
| ![Right-click menu with keys](docs/media/menu.gif) | |

## What it does

- Plays songs, albums, playlists and Liked Songs, and keeps going with similar songs at the end.
- Shows your library, search, artist and album pages, podcasts, and a profile page with your top artists and songs.
- Creates and edits playlists, and tells you when a song is already in one.
- Lets you reorder the queue, and move playback to your phone or a speaker.
- Starts and joins Jams.
- Has a keyboard shortcut for almost everything (Settings lists them), a tray icon and song notifications.

**In the next version:**

- Effects and a 10-band equalizer that opens over any page (Windows).
- Your own effects (Windows): save the equalizer as one or write a few lines of text, give it a key, and share it with a
  code.
- A small player that stays on top of other windows and opens when you point at it.
- DJ decks (Windows): beat matching, loops, cue points, scratching, beat jumps, high, mid and low, a second output for
  headphones, MIDI controllers, and keys you can change. They are off until you turn them on in Settings, because
  Spotify's [developer policy](https://developer.spotify.com/policy) does not allow apps to mix songs. Use them at your
  own risk.
- DJ sets (Windows): put songs in a list and Rustify mixes them. Leave it on Auto, pick each transition, draw it, or write
  it. Record a mix and play it again. A set is shared with a code you copy and paste.
- Updates with one click.

There are no lyrics yet, and search shows at most 10 results of each kind, which is Spotify's limit for personal apps.

## Performance

| Rustify 0.1.0 | Measured |
|---|---|
| Window opens in | 0.8 to 0.9 s |
| Memory, home page, idle | 111 to 113 MB, plus 49 MB for Spotify's player |
| CPU, idle | 0.3 % |
| Program size | 22.7 MB, plus Spotify's player (10 MB download) |

Measured on a Ryzen 5 5600X with Windows 11. The method, the limits of these numbers and what was improved are in
[docs/performance.md](docs/performance.md).

## Install

**Windows 10 or 11:** download [Rustify-Setup.exe](https://github.com/fozenistaken/rustify/releases/latest/download/Rustify-Setup.exe)
(8 MB) and open it. It installs for your account only and starts Rustify.

**macOS 13 or newer, Apple Silicon:** download [Rustify.dmg](https://github.com/fozenistaken/rustify/releases/latest/download/Rustify.dmg),
open it and drag Rustify to Applications.

The downloads are not signed, so your system warns you the first time:

- Windows: **More info**, then **Run anyway**.
- macOS: open Rustify once, then **System Settings > Privacy & Security > Open Anyway**.

You can check a download against `SHA256SUMS.txt` on the
[release page](https://github.com/fozenistaken/rustify/releases/latest), or [build it yourself](CONTRIBUTING.md).

**Update:** 0.1.0 opens the download page. From the next version, press **Update** at the top of Rustify when it appears: it installs and reopens by itself, and keeps your settings and sign-in. On macOS the button opens the download page.

**Uninstall:** on Windows, use Settings > Apps. It also removes your settings and saved sign-ins. Spotify's player keeps
its own folder, `%LOCALAPPDATA%\soloist`, which you can delete.

## Set up

Rustify walks you through four steps when it opens:

1. **Create your Spotify app.** A button opens Spotify's dashboard. Create an app with any name, add the redirect URI
   that Rustify shows, tick **Web API**, and paste the Client ID into Rustify.
2. **Install the player.** Rustify downloads Spotify's own player, [Soloist](https://github.com/spotify/soloist), by itself.
3. **Add your player key.** A button opens the key page. Copy the key and paste it into Rustify.
4. **Sign in.** One browser tab covers your library, the player and Jam. Spotify may ask you to agree twice.

If Rustify asks you to connect it, open Spotify on your phone, tap the speaker icon and pick Rustify.

**Want help from an AI?** Press **Set up with AI** in Rustify and paste the text into your assistant. It follows
[AI_SETUP.md](AI_SETUP.md). Never paste your player key, password or Client Secret into a chat.

## Good to know

- **Why your own Spotify app?** Spotify limits a personal app to its owner and five added people, so one shared app
  can't serve everyone. Yours is free with Premium.
- **The player expires.** Each version of Soloist stops about 90 days after Spotify built it. Rustify then shows an
  **Update player** button.
- **Too many requests.** Spotify can block an app for hours if it asks too often. Rustify saves pages on your disk and
  spaces out its requests to avoid that.
- **Unofficial parts.** Playback and your library use Spotify's official player and Web API. Jam, autoplay of similar
  songs, and signing the player in for you use Spotify services that are not documented for other apps. They can
  stop working at any time, and Spotify may not approve of them.
- **Your data.** Sign-ins are stored in Windows Credential Manager or the macOS Keychain. Rustify talks only to Spotify,
  asks GitHub at start whether a new version is out, and has no tracking.

## Help

Ask on the [support Discord](https://discord.purefx.dev), or open an issue here. Never post your player key or Client Secret.

## Contributing

Build notes and code rules are in [CONTRIBUTING.md](CONTRIBUTING.md).

## Licence

[MIT](LICENSE). The Spotify logo and like icons in `app/assets/spotify` belong to Spotify and are not covered by it.
Soloist is Spotify's software under Spotify's own terms and is not part of this repository.

Rustify is an independent project. It is not made, endorsed or supported by Spotify. Spotify is a trademark of
Spotify AB. This is also a different project from other apps named Rustify.
