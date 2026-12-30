rbx [placeId] [build.rbxl] [job]     plays your published Roblox game in the real app, out of sight.

rbx 1234567890 game.rbxl <<'EOF'
--@ click "New Game" max=60s
--@ client until onscreen("Wave 1") max=20s
--@ key W 2s measure
--@ server return workspace.Map:GetAttribute("Built")
--@ shot to=C:/tmp/start.png
EOF

This one call puts the build up if it has changed (private games only), opens the game, plays the job and answers. WAIT: make the same call again. The game stays open 10 minutes for the next job from this folder, which needs no placeId: rbx '--@ shot'. In PowerShell put the job into a file: rbx job.txt

Parts run in order, the first error ends the job. Answered: `return`, `print`, the game's errors. A failed `assert` is a FAIL. R[1] is what part 1 returned; locals do not cross parts.

--@ server, --@ client  Luau, here or on the lines under it, at once. server: `player` is yours. client: onscreen("words") or onscreen(thing) returns true, or false and why
--@ server until <Luau>  waits until it is true, then runs the code under it. client too
--@ key W 2s  holds it. --@ type hello world  into the focused box. --@ wait 3s
--@ mouse 300 -40  turns the view, pixels. --@ press MouseButton1 0.2s
--@ click "Buy"  a button's words or path (PlayerGui.Shop.Buy). Waits until a screen has buttons, then 3 s for this one. --@ hover: the same
--@ shot [name] [of=Workspace.A,Workspace.B] [to=file.png]  what the player sees; of= aims at things or cuts out a gui
--@ noerrors  fails if the game logged an error since the last job. --@ log  its console, also of a closed game
--@ tree [Workspace.Map]  what is there, also in ReplicatedStorage. --@ size 844x390  the window
--@ stop  as the last line: closes the game, also after an error. Alone: at once, and ends a job that runs
Any line may end with max=60s (default 30s, most 30m), try (its error ends nothing), measure (frame times).

A game that is not yours, only to watch: rbx --as 2 join <placeId or link>, then rbx --as 2 shot C:/tmp/a.png, log, and stop, or it stays open. No keys, clicks or code there.

A free test player plays. Several at once: rbx --as 1 ..., rbx --as 2 ... Who there is, and what they play: rbx accounts

OK | FAIL your code or test | BAD the call, nothing ran | WAIT | BUSY try later | BROKEN Roblox failed | TICKET ask the owner: a sign-in (rbx login) or an age check
