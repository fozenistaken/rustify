**New in 0.2.1**

- **Whole songs on the decks:** a deck now holds a full song, up to 8 minutes, so you can set up the next one anywhere in
  it. Spotify sends a song at normal speed, so give it a head start: load the first song while it is paused. Without one,
  about 26 seconds of the next song load. Each deck shows how much is loaded.
- **Decks, sets, equalizer and effects on Mac (experimental):** macOS 14.2 or newer. Nobody has tried them on a real Mac
  yet, so expect rough edges and tell us what breaks. Your Mac asks for permission to record system audio, which Rustify
  uses only to hear its own player.
- The bar at the bottom shows the song you hear, also while the other deck loads.
- Loading a song on one deck no longer changes the speed of the other.
- The R in the logo has a longer leg.

The decks are off until you turn them on in Settings: Spotify's
[developer policy](https://developer.spotify.com/policy) does not allow apps to mix songs, so use them at your own risk.

**Install or update.** It needs Spotify Premium. From 0.2.0 on Windows, press **Update** at the top of
Rustify. Otherwise install over the old version; your settings and sign-in stay.

- **Windows 10 or 11:** download `Rustify-Setup.exe` and open it.
- **macOS 13 or newer, Apple Silicon:** download `Rustify.dmg`, open it and drag Rustify to Applications.

The files are not signed, so your system warns you the first time. The
[README](https://github.com/fozenistaken/rustify#install) shows how to continue.

Stuck? Ask on the [support Discord](https://discord.purefx.dev).
