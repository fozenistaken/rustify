# Performance

Measured on 2026-12-23 with Rustify 0.1.0 (release build) on a Ryzen 5 5600X (12 threads), 32 GB of memory, Windows 11.

| | Run 1 | Run 2 |
|---|---|---|
| Start to window | 925 ms | 840 ms |
| Private memory, home page | 111.4 MB | 113.3 MB |
| CPU, share of one core | 3.32 % | 3.81 % |
| CPU, share of the whole processor | 0.28 % | 0.32 % |

## How

[tools/measure.ps1](../tools/measure.ps1) starts the program, times the window, waits 8 seconds and then samples for 12.
Rustify ran with its home page filled from the disk cache and without network requests (`RUSTIFY_OFFLINE=1`), and with
no player running.

Spotify's player was read separately while signed in and paused: 49 MB in two processes. Add it to Rustify's own
memory for the total.

Repeat it with Rustify closed:

```powershell
powershell -ExecutionPolicy Bypass -File tools\measure.ps1 -Exe app\target\release\Claude-rustify.exe -Settle 8 -Seconds 12
```

The script closes the copy it started. If the player is set up, its memory is in `TotalMB`.

## What was improved

**Covers no longer pile up.** Every cover that had been shown stayed in memory as a full picture, about 1.6 MB each.
Now a cover that has been off the screen for a minute gives its picture back, and only the 400 most recent keep their
compressed file.

| Test with 420 covers of 640 x 640 | Private memory |
|---|---|
| All decoded, as before | 693 MB |
| After the clean-up | 37 MB |

This is a test of the clean-up without a graphics card, not of a long listening session.

**Fewer requests to Spotify.** Pages come from the disk first and are refreshed only when they are old, so opening the
same page again costs nothing for up to an hour.

## Not measured

- Memory and CPU while playing, and after hours of use.
- The official Spotify app on the same PC, so there is no comparison here.
- macOS.
