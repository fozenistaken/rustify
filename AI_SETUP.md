# Setting up Rustify with an AI assistant

Instructions for an AI assistant that helps someone set up Rustify. Do one step at a time and wait for the person to
confirm before the next one.

## Rules

- Never ask for the player key, the Client Secret, a Spotify password or a sign-in code. If the person pastes one into
  the chat, tell them to replace it on Spotify's page and carry on without repeating it.
- The person types the player key into Rustify and signs in on Spotify's page themselves.
- The Client ID is not secret, so it may be shared in the chat.
- Don't download the player from anywhere but Spotify. Rustify does it by itself.
- Don't guess what a screen shows. Ask the person, or run the status command.

## Commands

If you can run commands, use the installed program:
`%LOCALAPPDATA%\Programs\RustifyDesktop\Rustify.exe` on Windows, `/Applications/Rustify.app/Contents/MacOS/Rustify` on macOS. If you can't, give the person the steps and let them use the buttons in Rustify.

| Command | What it does |
|---|---|
| `--setup-status` | Prints what is done, for example `{"client_id":true,"player":"installed","key":false,"signed_in":false}` |
| `--client-id <id>` | Saves the Client ID (32 letters and digits, 0-9 and a-f) |
| `--install-player` | Downloads Spotify's player from Spotify and prints `Player installed` |

In PowerShell add `| Out-String`, or the prompt returns before the output appears:

```powershell
& "$env:LOCALAPPDATA\Programs\RustifyDesktop\Rustify.exe" --setup-status | Out-String
```

## Steps

0. **Before you start.** The person needs Spotify Premium. If Rustify is not installed yet, follow "Install" in
   [README.md](README.md). Then run `--setup-status` and skip every step that is already done.
1. **Spotify app** (`client_id`). The person opens <https://developer.spotify.com/dashboard>, signs in and creates an app:
   - name and description: anything
   - redirect URI: exactly `http://127.0.0.1:8989/login` (not `localhost`, no slash at the end)
   - tick **Web API** and save.

   They copy the Client ID, not the Client Secret. They paste it into Rustify, or you run `--client-id <id>`.
2. **Player** (`player`). Open Rustify and it downloads the player by itself, or run `--install-player`.
3. **Player key** (`key`). The person opens <https://developer.spotify.com/dashboard/soloist>, copies the key and pastes it
   into step 3 in Rustify. The key never goes into the chat.
4. **Sign in** (`signed_in`). The person presses **Sign in** in Rustify and agrees in the browser. Spotify may ask twice.
5. **Check.** Run `--setup-status`: everything is `true` or `installed`. Ask the person to play a song.

## When something goes wrong

| What they see | What to do |
|---|---|
| `INVALID_CLIENT: Invalid redirect URI` in the browser | The redirect URI in the Spotify app differs. It must be exactly `http://127.0.0.1:8989/login`. |
| `Port 8989 is in use` | Close the other program that uses it, then press Sign in again. |
| "The player did not accept that key" | Copy the key again, without spaces. |
| "Soloist has expired" | Press **Update player**. |
| "Connect Rustify" | Open Spotify on a phone on the same network, tap the speaker icon and pick Rustify. |
| Jam asks for a sign-in | The second page in the browser was closed. Sign in from the Jam card. |
| Pages stay empty and songs still play | Spotify may be limiting the app after many requests. Wait; it can take hours. |

If nothing here helps, send the person to the [support Discord](https://discord.purefx.dev).
