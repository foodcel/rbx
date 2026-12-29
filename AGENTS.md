# For agents

**You want to use rbx?** Run `rbx` and read the page it prints (`PAGE.md`). Nothing below is for you.

**You want to change rbx?** Read on.

- `cargo test` and `lune run tests/guest.luau`. Neither needs Roblox. Some tests start small programs on a hidden desktop: run nothing else heavy beside them.
- `docs/DESIGN.md`: how both halves talk, and what must never happen.
- The page an agent reads is `PAGE.md`. A change to what rbx does changes that page in the same pull request, and keeps it short.
- `LIVE_HOME=<empty folder>` runs your build beside an installed rbx. The usual folder is `%LOCALAPPDATA%\live`.
- Never in git: keys, account names or numbers, somebody's place.

## The code

| | |
|---|---|
| `src/job.rs` | reads a job |
| `src/play.rs` | follows it |
| `src/app.rs` | minds the clients: who plays, the window, memory, the end |
| `src/login.rs` | the test accounts' own browsers, and the ticket for each start |
| `src/log.rs` | reads Roblox's log |
| `src/cloud.rs` | the only file that sees the key |
| `src/pack.rs` | puts the helper into a copy of the place |
| `src/wall.rs` | what kit & rbx interface shows |
| `src/win.rs` | every call to Windows |
| `guest/` | the helper inside the game. `vm.luau` runs our bytecode where there is no `loadstring` |

## Commands that no agent needs

- `rbx publish <place.rbxl> <placeId>` puts a build up. `rbx pack <place.rbxl> <out.rbxl>` only makes the copy with the helper in it.
- `rbx wait`, `log [all]`, `shot [file]`, `stop [all]`: the same as `'--@ log'`, `'--@ shot'` and `'--@ stop'`.
- `rbx --as <userId> login`: signs in again an account that Roblox has signed out.
- `rbx --as <userId> join <link>`: sends a test account into the game behind a link. No job runs there.
- `rbx window on|off`, `rbx guard on|off`, `rbx accounts`: the owner's switches, also in kit & rbx interface.
- One file with many keys instead of `key`: `config.json` with `{ "keys": "<file>", "label": "<text of the line above the key>" }`.

## A try in real Roblox

`tests/room` is a small room with our own content, and a job that tries every kind of line. In a private place of your own:

```
rojo build tests/room -o target/room.rbxl
rbx <placeId> target/room.rbxl tests/room/job.luau
```

## A release

Set the version in `Cargo.toml` and `icon/rbx.rc`, write `RELEASE.md`, merge, then push a tag like `v1.0.1`. GitHub builds it and makes the release. `install.sh` builds and installs from the source on a PC that develops rbx.
