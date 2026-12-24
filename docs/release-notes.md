**New in 0.2.2**

- **Songs that get stuck:** when a song hangs while loading, stops halfway or stays at its end for 12 seconds, Rustify
  restarts its player and goes on with the same song, or with the next one if it had ended. It does this at most once every
  10 minutes.
- If that does not help, Rustify tells you that Spotify is not sending the song, instead of showing a player that stands
  still. That happened to many people during the Spotify outage of 24 December.
- During a Jam or on the decks it only tells you, so nothing you are mixing is interrupted.

The restart is new and has had little use with real songs so far. If it does something odd, tell us.

**Install or update.** It needs Spotify Premium. From 0.2.0 or 0.2.1 on Windows, press **Update** at the top of
Rustify. Otherwise install over the old version; your settings and sign-in stay.

- **Windows 10 or 11:** download `Rustify-Setup.exe` and open it.
- **macOS 13 or newer, Apple Silicon:** download `Rustify.dmg`, open it and drag Rustify to Applications.

The files are not signed, so your system warns you the first time. The
[README](https://github.com/fozenistaken/rustify#install) shows how to continue.

Stuck? Ask on the [support Discord](https://discord.purefx.dev).
