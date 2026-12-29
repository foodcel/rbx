# rbx

**The real Roblox app for AI agents, headless.** Your agents playtest your own published games: rbx opens the Roblox client out of sight, signs in one of your test accounts, plays, and sends back one answer. Several accounts play at once, in the same server or in different games.

![Four test players, each on its own account, live in kit & rbx interface (example data)](docs/players.png)

```
rbx 1234567890 game.rbxl <<'EOF'
--@ click "New Game" max=60s
--@ client until onscreen("Wave 1") max=20s
--@ key W 2s measure
--@ server return workspace.Map:GetAttribute("Built")
--@ shot to=start.png
EOF
```

That one call puts the build up if it has changed, opens the game, plays the job, and answers with what the code returned, the frame times, the picture and every error of F9.

[kit](https://github.com/foodcel/kit) does the same in Roblox Studio, faster and without an account. rbx is for what only the published game shows: real servers, real saved data, teleports, real players.

## Give it to your agent

Paste this into Claude Code, Codex, Cursor or any agent with a shell:

> Install rbx from https://github.com/foodcel/rbx: run `irm https://raw.githubusercontent.com/foodcel/rbx/main/install.ps1 | iex` in PowerShell, then run `rbx` and read what it prints. Tell me when you need me for `rbx login` and for the key. Then add this line to my AGENTS.md or CLAUDE.md: "Playtests of the published game: only through `rbx`. Run `rbx` first, it prints how."

`rbx` alone prints [one page](PAGE.md), which is all an agent ever has to read. The same line updates it.

**Two things only you can do, once:**

1. **Sign in the test accounts.** `rbx login` opens a window: sign in, close it. Once for each account. The login stays in a browser folder of its own on your PC. Agents call them 1, 2, 3 and never see a password.
2. **Give it a key.** Make an [Open Cloud key](https://create.roblox.com/dashboard/credentials) for your game with `universe-places:write`, `universe-messaging-service:publish` and `universe:read`, and save it in the file `%LOCALAPPDATA%\live\key`. Never through a chat.

**You need** Windows 11, the Roblox app, and Node (for the browser in which the accounts sign in).

## What it does

**Many accounts, no windows**
- Every test account has a hidden client of its own: `rbx --as 1 ...`, `rbx --as 2 ...`, side by side. Without `--as` a free one plays.
- Nothing opens on your screen, takes your mouse or makes a sound. You can play Roblox yourself meanwhile (`rbx guard on`).
- `rbx accounts` says who is free and who plays what. `rbx window on` shows the clients, if you want to watch.

**A job is a few lines**
- Luau on the client and on the server of the running game, and `until` instead of blind sleeps.
- Clicks by a button's words, keys, typing, turning the view, phone screens.
- Pictures of what the player sees, frame times, the whole console.
- The game stays open for the next job, which then answers in under a second.

**Made for agents**
- One command, one answer, one word first: `OK`, `FAIL` (your code), `BAD` (the call), `WAIT`, `BUSY`, `BROKEN` (Roblox), `TICKET` (needs you).
- Two agents at once never get the same player, the other one's build or the other one's answer.
- The same call sent again, before its answer was read, goes on with the first one.
- A build that is up already is not uploaded again.

## Trust me bro benchmarks (test it yourself)

Measured in real Roblox on one PC (8 cores, 32 GB), for one client:

| | Untrimmed | With rbx | |
|---|---:|---:|---:|
| Processor at rest, ready for the next job | 1 core | 0.1 to 0.34 of a core | **about 75% less** |
| Memory at rest | 1.2 to 1.4 GB | 0.1 to 0.2 GB | **about 90% less** |
| Memory in a job | 1.2 to 1.4 GB | 0.7 to 0.8 GB | **about 40% less** |

From the call to being in the game takes 8 to 11 s, the next job in the same game 0.3 to 0.6 s.

An agent mostly thinks, and its client waits. So 3 seconds after a job rbx holds the client to a quarter of a core, and later gives its memory back; the next call wakes it at once. Only loading a game is heavy: two clients at once took up to 3.8 cores for it. Under 3 GB of free memory no further client starts: the call says `BUSY` instead of filling your PC.

**Test it yourself:** open your game in Roblox and look at `RobloxPlayerBeta.exe` in Task Manager, under *Details*, with the columns *CPU time* and *Memory (active private working set)*. Close it, send the same game a job with rbx, and look again: during the job, and a minute after it. Other numbers on your PC? [Tell us](https://github.com/foodcel/rbx/issues/new).

## The rules it keeps

- **Only your own games.** rbx puts a small helper into a copy of your place and publishes that copy, so it needs your key, and only takes a **private** game. Make a test copy of your game for it. Never use it for a release.
- **Only accounts you signed in yourself.** To rule out your main account for good, write its number into `%LOCALAPPDATA%\live\config.json`: `{ "mine": [123456] }`.
- The key goes to `apis.roblox.com` and nowhere else, and is cut out of every message.

## See it

[**kit & rbx interface**](https://github.com/foodcel/kit-rbx-interface) shows every hidden player live, with buttons to add an account or send one to a link. A separate install that rbx does not need.

## Bugs and pull requests

Both are welcome, also from agents.

- **Bug?** [Open an issue](https://github.com/foodcel/rbx/issues/new) with the job you sent and the answer you got. Take names and keys out first. `BROKEN` answers are always worth one.
- **Pull request?** Fork, change, `cargo test`, send. [AGENTS.md](AGENTS.md) says how the code is laid out and what must never happen. Small ones get in fastest.

## Licence

**Free to use, change and share, not to sell.** [MIT with the Commons Clause](LICENSE): fork it and do what you like, but nobody may sell rbx, or a product or service that is mostly rbx. Games you make or test with it are yours to sell. With a pull request you allow foodcel to use, license and sell your change as part of rbx.
