--!nocheck
-- What a player does: finds a button by its words, brings it into view, clicks, points, types, holds a key; and what he sees.
-- kit's input.luau; its Studio is the published app here. Both halves of the guest use its clock (`wait_for`), only the player's side the rest.
-- The one idea: Roblox gives a script of the game a mouse and a keyboard of its own (`CreateVirtualInput`), in the published app, too
-- (measured 25 Dec 2026). So nothing comes from outside.
local UIS, ME = game:GetService("UserInputService"), game:GetService("Players").LocalPlayer -- ME is nil on the server
local LEFT, CUT = Enum.UserInputType.MouseButton1, "its middle is off the screen, or cut off by the frame around it"
local INPUT = {}

local function fail(why) error(why, 0) end

-- `PlayerGui.Shop.Buy`, as a job writes it: without the player's name, which is the owner's.
local function named(x)
	local me = ME and ME.Character
	if me and x:IsDescendantOf(me) then return "the player's own " .. x.Name end
	if x == me then return "the player's character" end
	return (string.gsub(x:GetFullName(), "^Players%.[^.]*%.", ""))
end

-- The clock of all that waits: the one on the wall, as the game's own timers go. But 2 s in one frame are no frame: other programs can take the
-- whole processor for 15 s, and what the game had set going has had no turn in them (F346). They count for a quarter of a second, the rest is
-- `stood`. Who listens outside takes a silent Studio for a dead one: so each 5 s of `stood` say that it is `alive`.
local passed, stood, told, seen = 0, 0, 0, os.clock()
local function clock()
	local took = os.clock() - seen
	local counts = if took < 2 then took else 0.25
	passed, stood, seen = passed + counts, stood + took - counts, seen + took
	if INPUT.alive and stood - told > 5 then
		told = stood
		INPUT.alive()
	end
	return passed
end

-- A minute longer than on the wall is the most: code that takes 5 s in each frame would be waited for 20 times too long.
local function wait_for(seconds, f, pause)
	local began, before = clock(), stood
	while not f() and clock() - began + math.max(stood - before - 60, 0) < seconds do
		task.wait(pause or 1 / 60) -- not in each of 240 frames: `f` may read a whole screen
	end
	return f()
end

-- All gui things at a point, the topmost first. Points here count from the corner of the glass, as the mouse does; Roblox's own
-- `AbsolutePosition` begins under the top bar.
local function inset() return (game:GetService("GuiService"):GetGuiInset()) end
local function pile(at) return ME.PlayerGui:GetGuiObjectsAtPosition(at.X - inset().X, at.Y - inset().Y) end

-- Does a click end here? Studio's own rule, measured: also glass takes it, but nothing in a frame that is not Interactable does (F333).
local function takes(o)
	if not (o:IsA("GuiButton") or o:IsA("TextBox") or o.Active and not (o:IsA("ScrollingFrame") and not o.ScrollingEnabled)) then return false end
	while o and not (o:IsA("GuiObject") and not o.Interactable) do o = o.Parent end
	return o == nil
end

-- Can he not see through it? What stands in a group that has faded away is no wall (F336).
local function wall(o)
	local left = 1 - o.BackgroundTransparency
	while o do
		if o:IsA("CanvasGroup") then left *= 1 - o.GroupTransparency end
		o = o.Parent
	end
	return left > 0.5
end

-- What lies over this point; over x, if there is one. A picture alone does not count: nobody can tell a wall from a shine.
local function lid(at, x)
	for _, o in pile(at) do
		if x and (o == x or o:IsDescendantOf(x)) then return nil end
		if wall(o) or takes(o) then return `{named(o)} covers it` end
	end
	return x and CUT
end

-- Why he does not see the middle of x, or nil; and where that is, unless x is not on the screen at all.
local function unseen(x)
	if x:IsA("GuiObject") then
		local o, middle, cut = x, x.AbsolutePosition + x.AbsoluteSize / 2, false
		while o and o ~= game do
			if o:IsA("GuiObject") then
				if not o.Visible then return `{named(o)}.Visible is false` end
				local p = middle - o.AbsolutePosition -- scrolled out: what lies there now, its own panel perhaps, does not cover it (F335)
				cut = cut or o.ClipsDescendants and (p.X < 0 or p.Y < 0 or p.X > o.AbsoluteSize.X or p.Y > o.AbsoluteSize.Y)
			end
			if o:IsA("CanvasGroup") and o.GroupTransparency > 0.9 then return `{named(o)} has faded away: its GroupTransparency is {o.GroupTransparency}` end
			if o:IsA("LayerCollector") and not o.Enabled then return `{named(o)}.Enabled is false` end
			if o:IsA("LayerCollector") and not o:IsA("ScreenGui") then return `{named(o)} hangs in the world, not on the screen` end
			o = o.Parent
		end
		local at = middle + inset()
		return if cut then CUT else lid(at, x), at
	end
	local eye, middle = workspace.CurrentCamera, if x:IsA("Model") then x:GetBoundingBox().Position else x.Position
	local p, inside = eye:WorldToViewportPoint(middle)
	local at = Vector2.new(p.X, p.Y)
	if not inside then return if p.Z < 0 then "it is behind the camera" else "it is outside the picture", at end
	local rule, glass = RaycastParams.new(), {}
	for _ = 1, 50 do
		rule.FilterDescendantsInstances = glass
		local hit = workspace:Raycast(eye.CFrame.Position, middle - eye.CFrame.Position, rule)
		local o = hit and hit.Instance
		if not o or o == x or o:IsDescendantOf(x) then break end
		if math.max(o.Transparency, o.LocalTransparencyModifier) < 0.5 then return `{named(o)} is in front of it`, at end
		table.insert(glass, o)
	end
	return lid(at), at
end

-- One frame, and then `pile` is true. A Studio without a window loses what has moved out of its list of what lies where, until its gui gets
-- something new or a new ZIndex (F315): so one thing of each gui gets one and has its own back at once. Its position is read before that, or
-- the list would be made of the old ones; and the list is made behind `PreRender`, which a `task.wait` alone may not have reached yet.
local looked
local function look()
	for _, g in ME.PlayerGui:GetDescendants() do
		local o = g:IsA("ScreenGui") and g:FindFirstChildWhichIsA("GuiObject", true)
		if not o then continue end
		local was, _ = o.ZIndex, o.AbsolutePosition
		o.ZIndex = if was == 0 then 1 else 0
		o.ZIndex = was
	end
	game:GetService("RunService").PreRender:Wait()
	task.wait()
	looked = time()
end

-- Frame times until the function it gives back is called. 240 a second is the most our Studio makes (F344).
function INPUT.frames()
	local Run, all, began = game:GetService("RunService"), {}, os.clock()
	local hook = Run[if ME then "PreRender" else "Heartbeat"]:Connect(function(dt) table.insert(all, dt * 1000) end)
	local function disconnect() hook:Disconnect() end
	return function()
		task.wait() -- code without a pause holds up a frame that ends only now
		disconnect()
		table.sort(all)
		local function at(share) return string.format("%.1f ms", all[math.max(1, math.ceil(#all * share))] or 0) end
		return `{#all} frames of the {if ME then "player" else "server"} in {string.format("%.1f", os.clock() - began)} s: middle {at(0.5)}, 99 of 100 within {at(0.99)}, slowest {at(1)}`
	end, disconnect
end

local function plain(s) return string.lower(string.match((string.gsub(s, "%s+", " ")), "^ ?(.-) ?$")) end

local function own(o)
	if not (o:IsA("TextLabel") or o:IsA("TextButton") or o:IsA("TextBox")) or o.TextTransparency > 0.9 then return "" end
	return if o:IsA("TextBox") and o.Text == "" then o.PlaceholderText else o.ContentText
end

-- Hidden, switched off or faded away, with all that is in it?
local function gone(o)
	return o:IsA("GuiObject") and not o.Visible or o:IsA("LayerCollector") and not o.Enabled or o:IsA("CanvasGroup") and o.GroupTransparency > 0.9
end

-- The words that show on a thing: a hidden "Unequip" beside "Equip" is not on the button (F336).
local function words(o)
	local all = own(o)
	for _, c in o:GetChildren() do
		if not gone(c) then all ..= " " .. words(c) end
	end
	return all
end

-- All words that stand on the screen, or are scrolled out of it.
local function read(from, out)
	for _, o in from:GetChildren() do
		if gone(o) then continue end
		if string.find(own(o), "%S") then out[own(o)] = true end
		read(o, out)
	end
	return out
end

-- Up to eight of these words, those first that share the most pairs of letters with what was wanted.
local function some(set, want)
	local all, like = {}, {}
	for s in set do
		table.insert(all, s)
		like[s] = 0
		for i = 1, #want - 1 do like[s] += if string.find(string.lower(s), string.sub(want, i, i + 1), 1, true) then 1 else 0 end
	end
	table.sort(all, function(a, b) return if like[a] == like[b] then a < b else like[a] > like[b] end)
	return if #all == 0 then "nothing" else `"{table.concat(all, '", "', 1, math.min(8, #all))}"`
end

-- Do these words stand where he sees them?
local others = {} -- by those words, what else was there: an `until` asks in each frame, and to rank a whole screen each time slows the game
local function shows(text)
	local want, wrong = ` {plain(text)} `, nil
	for _, o in ME.PlayerGui:GetDescendants() do
		if not string.find(` {plain(own(o))} `, want, 1, true) then continue end
		local why = unseen(o)
		if not why then return true end
		wrong = wrong or `{named(o)}: {why}`
	end
	local there = others[text]
	if not wrong and (not there or time() - there.at > 1) then
		there = { at = time(), say = some(read(ME.PlayerGui, {}), string.lower(text)) }
		others[text] = there
	end
	return false, wrong or `no "{text}" on the screen. There is: {there.say}`
end

-- For the agent's own code: true, or false and why. So `assert(onscreen(x))` says it, too. `x` is a thing, or words.
local fresh = 60 -- so many in a row get a frame of their own; then all in one frame share it, or 500 things would take 8 s
function INPUT.onscreen(x)
	if not ME then error("onscreen(x) stands in a client part: only the player has a screen", 2) end
	if type(x) ~= "string" and (typeof(x) ~= "Instance" or not (x:IsA("GuiObject") or x:IsA("Model") or x:IsA("BasePart"))) then
		error(`onscreen(x) takes words, a gui object, a part or a model, not {if typeof(x) == "Instance" then x.ClassName else tostring(x)}`, 2)
	end
	fresh = if looked == time() then fresh - 1 else 60
	if fresh > 0 then look() end
	if type(x) == "string" then return shows(x) end
	local why = unseen(x)
	return why == nil, why and `{named(x)}: {why}`
end

-- The button a label belongs to: the one it lies on, not one behind the wall or the picture it stands on; or a clear one over it.
local function on_button(label, at)
	local under = false
	for _, o in pile(at) do
		if o:IsA("GuiButton") and (under or takes(o)) then return o end
		if under and (wall(o) or o:IsA("ImageLabel")) then return nil end
		under = under or o == label
	end
	return nil
end

-- The thing with these words and the button that must react; else nil, what is wrong, and whether the screen has no button at all yet.
-- Exact words are 3, words inside longer ones 2, a mere Name 1; a label, and a button without words that has them as its Name, half less.
-- A button that has the words and something over it does not give way to a lesser one: `click "Delete"` had pressed "Delete all" (F334).
local function by_words(text)
	local want, best, hits, press, buttons, wrong, covered = plain(text), 0, {}, {}, {}, nil, 0
	for _, o in ME.PlayerGui:GetDescendants() do
		local button = (o:IsA("GuiButton") or o:IsA("TextBox")) and o
		if not button and (not o:IsA("TextLabel") or o:FindFirstAncestorWhichIsA("GuiButton")) then continue end
		local has = if button then words(o) else own(o)
		local silent = not string.find(has, "%S")
		has = string.match(if silent then o.Name else has, "^%s*(.-)%s*$")
		if button then buttons[o] = has end
		has = ` {plain(has)} `
		local rank = if has == ` {want} ` then 3 elseif string.find(has, ` {want} `, 1, true) then 2 elseif plain(o.Name) == want then 1 else 0
		if rank == 0 or silent and not button then continue end
		if silent or not button then rank -= 0.5 end
		local why, at = unseen(o) -- dear, so only for what has the words
		local scrolls = why == CUT and o:FindFirstAncestorWhichIsA("ScrollingFrame")
		local over = at and why and why ~= CUT
		if not button and (over or not why) then
			button = on_button(o, at)
			why = why or not button and `no button is under it. To click there all the same: --@ click {named(o)}`
		end
		if why and not scrolls then
			local says = `"{text}" is there, but {why}`
			if over and button and math.ceil(rank) > covered then covered, wrong = math.ceil(rank), says end
			wrong = wrong or says
		elseif rank >= best then
			if rank > best then best, hits, press = rank, {}, {} end
			if not table.find(press, button or o) then -- a label and the button under it may both say it
				table.insert(hits, o)
				table.insert(press, button or o)
			end
		end
	end
	if covered > math.ceil(best) then hits = {} end
	if #hits == 1 then return hits[1], press[1] end
	local there = {}
	for o, has in if #hits == 0 then buttons else {} do
		local why = unseen(o)
		if not why or why == CUT and o:FindFirstAncestorWhichIsA("ScrollingFrame") then there[has] = true end
	end
	if #hits == 0 then return nil, wrong or `no button says "{text}". On the screen: {some(there, want)}`, next(there) == nil end
	local first, second = named(hits[1]), named(hits[2])
	return nil, `{#hits} buttons say "{text}". ` .. if first ~= second then `Name one by its path: --@ click {first}, or {second}`
		else `All are {first}: give yours a Name of its own in a client part, then click it by its path`
end

-- The thing at this path. A name may hold dots, and of several things that share one `Post[2]` is the second, so every way is tried; `far` is
-- how far the best came.
local function follow(from, path, far)
	if path == "" then return from end
	local count = {}
	for _, c in from:GetChildren() do
		if string.sub(path, 1, #c.Name) ~= c.Name then continue end
		count[c.Name] = (count[c.Name] or 0) + 1
		local n, rest = string.match(path, "^%[(%d+)%](.*)", #c.Name + 1)
		rest = rest or string.sub(path, #c.Name + 1)
		if n and tonumber(n) ~= count[c.Name] or rest ~= "" and string.sub(rest, 1, 1) ~= "." then continue end
		local x = follow(c, string.sub(rest, 2), far)
		if x then return x end
	end
	if not far.path or #path < #far.path then far.from, far.path = from, path end
	return nil
end

-- The thing a job names by a path (`path` in job.rs), or nil, why not, and whether it may still come.
local function at_path(text)
	local far, root, rest = {}, string.match(string.gsub(text, "%[%s*[\"'](.-)[\"']%s*%]", ".%1"), "^(%w+)%.?(.*)$")
	local top = if root == "Workspace" then workspace elseif root == "Character" then ME and ME.Character elseif root == "ReplicatedStorage" then game:GetService(root) else ME and ME:FindFirstChildOfClass("PlayerGui") or game:GetService("StarterGui")
	if not top then return nil, `there is no {text}: the player has no character yet`, true end
	local x = follow(top, rest, far)
	if x then return x end
	local there = {}
	for _, c in far.from:GetChildren() do there[c.Name] = true end
	return nil, `{named(far.from)} has no "{far.path}". It has: {some(there, string.lower(far.path))}`
end

local function by_path(text)
	local x, why, none = at_path(text)
	if not x then return nil, why, none end
	if x:IsA("ClickDetector") then x = x.Parent end
	if x:IsA("GuiObject") or x:IsA("BasePart") or x:IsA("Model") then return x, x end
	return nil, if not x:IsA("ProximityPrompt") then `{named(x)} is a {x.ClassName}: nothing to click`
		else `{named(x)} takes a key: --@ key {x.KeyboardKeyCode.Name} {x.HoldDuration + 0.2}s, within {x.MaxActivationDistance} studs of it`
end

function INPUT.hands()
	return INPUT.hand or UIS:CreateVirtualInput() or fail("this Roblox app gives a script no mouse and keyboard of its own (CreateVirtualInput is nil)")
end

-- What must be undone also when the part is broken off in the middle: a key that is down.
local open = {}
local function after(undo)
	open[undo] = true
	return function()
		open[undo] = nil
		undo()
	end
end
local function listen(signal, f)
	local hook = signal:Connect(f)
	return after(function() hook:Disconnect() end)
end
function INPUT.let_go()
	for undo in table.clone(open) do
		open[undo] = nil
		pcall(undo)
	end
end

-- What the hand does. A new game runs for a while before its input is connected, up to 1.2 s on a full PC: Studio refuses then, and loses without
-- a word what comes in the very frame that connects it (F332). So a game's first input goes out once more if `got` says that it did not arrive.
local function send(got, what, ...)
	local began, sure = clock(), INPUT.hand ~= nil or not got
	while true do
		local hand = INPUT.hands()
		local fine, e = pcall(hand[what], hand, ...)
		if fine and not sure then
			local sent, frames = clock(), 0 -- drawn ones: only they bring input
			local off = listen(game:GetService("RunService").RenderStepped, function() frames += 1 end)
			wait_for(10, function() return got() or frames > 3 and clock() - sent > 0.05 end)
			off()
			sure = true -- by now it is connected
			if not got() then continue end
		end
		if fine then INPUT.hand = hand return end
		-- Roblox's loading screen fades out over a game that runs already: what lies under it gets the time that a lid of the game gets
		local lid = string.find(tostring(e), "hits CoreGUI", 1, true)
		if lid and clock() - began > 3 then fail("something of Roblox's own lies over it: the chat, the player list or a menu") end
		if clock() - began > 10 or not lid and not string.find(tostring(e), "input pipeline", 1, true) then fail(`the Roblox app does not do this: {e}`) end
		INPUT.hand, sure = nil, not got
		task.wait()
	end
end

-- Scrolls the frames around x so far that its middle comes into them.
local function bring(x)
	local o = x:FindFirstAncestorWhichIsA("ScrollingFrame")
	while o do
		local half = o.AbsoluteWindowSize / 2
		local off = x.AbsolutePosition + x.AbsoluteSize / 2 - o.AbsolutePosition - half
		if o.ScrollingEnabled and (math.abs(off.X) > half.X or math.abs(off.Y) > half.Y) then o.CanvasPosition += off end
		o = o:FindFirstAncestorWhichIsA("ScrollingFrame")
	end
end

-- What the picture leaves for the gui. A new game's picture shrinks once, and its gui moves one drawn frame later: a click whose place is
-- from before that goes past the button (F341).
local function room()
	local camera = workspace.CurrentCamera -- a game may be without one for a moment
	return camera and camera.ViewportSize - inset()
end

-- `find` is "words" or "path". What still slides in or lies under a lid gets 3 s from when it is there, a screen without it 3 s, one without
-- any button is still loading: `max`.
function INPUT.click(find, text, hover, max)
	local began, since, last, size, x, button, at = clock(), clock(), nil, nil, nil, nil, nil
	while true do -- until it stands still where he sees it
		look()
		local had, now, why, none = x, room(), nil, nil
		x, button, none = (if find == "words" then by_words else by_path)(text)
		if none or x and not had then since = clock() end
		if x then
			why, at = unseen(x)
			if why == CUT then bring(x) end
			why = why and `{named(x)}: {why}`
		else
			why = button
		end
		local late = clock() - since > 3
		if why and (late or clock() - began > max * 0.9) then fail(why) end
		if not why and last and ((at - last).Magnitude < 1 and now == size or late) then
			local sent = clock()
			send(function() return (UIS:GetMouseLocation() - at).Magnitude < 1 end, "SendMousePosition", at)
			local waited = clock() - sent > 0.1 -- under Roblox's loading screen, or for the input: the button may have gone since
			task.wait()
			if (room() == now or late) and not waited then break end
		end
		last, size = not why and at, now
		task.wait(1 / 60) -- at 240 frames a second what slides in slowly would seem to stand
	end
	if hover then return "" end

	local done, o, detector, before = false, x, nil, read(ME.PlayerGui, {})
	while not x:IsA("GuiObject") and not detector and o ~= workspace do
		detector, o = o:FindFirstChildWhichIsA("ClickDetector", o == x), o.Parent
	end
	-- `Activated` is silent on a button that is not Active, and a box shows it by its focus
	local signs = if detector then { detector.MouseClick }
		elseif button:IsA("GuiButton") then { button.Activated, button.MouseButton1Click }
		elseif button:IsA("TextBox") then {}
		else { UIS.InputBegan }
	for i, sign in signs do signs[i] = listen(sign, function() done = true end) end
	local up = after(function() send(nil, "SendMouseButton", at, LEFT, false) end)
	send(nil, "SendMouseButton", at, LEFT, true)
	task.wait(1 / 60)
	up()
	local came = wait_for(1, function() return done or UIS:GetFocusedTextBox() == button or not button:IsDescendantOf(game) end)
	for _, off in signs do off() end
	if not came then
		local far = detector and ME.Character and (ME.Character:GetPivot().Position - x:GetPivot().Position).Magnitude
		fail(`the click came, but {named(button)} did not react` .. if far then `: it reaches {detector.MaxActivationDistance} studs, the player stands {far // 1} away`
			elseif button:IsA("GuiButton") and not button.Interactable then ": its Interactable is false"
			elseif UIS.MouseBehavior ~= Enum.MouseBehavior.Default then ": the game holds the mouse"
			else "")
	end
	if not button:IsA("GuiButton") then return "" end
	local fresh, gone
	wait_for(0.5, function() -- what comes later than that is a matter for `until`
		fresh, gone = read(ME.PlayerGui, {}), table.clone(before)
		for s in before do if fresh[s] then fresh[s], gone[s] = nil, nil end end
		return next(fresh) or next(gone)
	end)
	return `clicked {named(x)}, and it reacted. ` .. if next(fresh) then `New on the screen: {some(fresh, "")}`
		elseif next(gone) then `Gone from the screen: {some(gone, "")}`
		else "No word on the screen has changed"
end

function INPUT.key(name, seconds)
	local came, key = false, Enum.KeyCode[name]
	local off = listen(UIS.InputBegan, function(i) came = came or i.KeyCode == key end)
	local function got() return came end
	local up = after(function() send(nil, "SendKey", false, key) end)
	send(got, "SendKey", true, key)
	wait_for(seconds, function() end, 0)
	up()
	wait_for(1, got)
	off()
	if not came then fail(`the game has not seen {name}`) end
end

function INPUT.type(text)
	local box, there = UIS:GetFocusedTextBox(), {}
	if not box then
		for _, o in ME.PlayerGui:GetDescendants() do
			if o:IsA("TextBox") and not unseen(o) then there[if own(o) == "" then o.Name else own(o)] = true end
		end
		fail(`no text box has the focus. Right: --@ click on one first. On the screen: {some(there, "")}`)
	end
	local came = false -- a box may clear itself at once: a code that is right, a letter where only numbers go
	local off = listen(box:GetPropertyChangedSignal("Text"), function() came = true end)
	local function got() return came end
	send(got, "SendTextInput", text)
	wait_for(1, got)
	off()
	if not came then fail(`{named(box)} takes no text{if box.TextEditable then "" else ": its TextEditable is false"}`) end
	if not string.find(box.Text, text, 1, true) then return `{named(box)} now says "{box.Text}"` end
end

-- Turns the view as a mouse does. Roblox gives a window that is not the active one no mouse movement (`SendMouseDelta`: "cursor is not
-- locked"; `InputChanged` comes with a Delta of 0), and ours never is the active one. So the scripts of the packed copy ask `_G.live_mouse`
-- before they ask Roblox (src/pack.rs), for one frame. Roblox's own camera goes on from where it looks: that one is turned itself.
function INPUT.mouse(x, y)
	local asked, camera = false, workspace.CurrentCamera
	local was = camera.CFrame
	local function delta()
		asked = asked or time()
		return if asked == time() then Vector2.new(x, y) else nil -- `time` stands still in a frame
	end
	_G.live_mouse = delta
	local clear = after(function() if _G.live_mouse == delta then _G.live_mouse = nil end end)
	wait_for(0.2, function() return asked end)
	task.wait()
	clear()
	if asked and UIS.MouseBehavior ~= Enum.MouseBehavior.Default then return end
	local pitch, yaw = was:ToOrientation()
	local want = CFrame.fromOrientation(math.clamp(pitch - y * 0.0015 * math.pi, -1.39, 1.39), yaw - x * 0.002 * math.pi, 0).LookVector -- its own speed
	camera.CFrame = CFrame.lookAlong(camera.CFrame.Position, want)
	task.wait()
	task.wait()
	if camera.CFrame.LookVector:Angle(want) > math.max(0.02, was.LookVector:Angle(want) / 2) then
		fail("the game turns its camera itself and has not asked for the mouse (GetMouseDelta): turn it through the game's own code in a client part")
	end
end

function INPUT.press(button, seconds)
	local at = workspace.CurrentCamera.ViewportSize / 2
	local kind, came = Enum.UserInputType[button], false
	local off = listen(UIS.InputBegan, function(i) came = came or i.UserInputType == kind end)
	local function got() return came end
	local up = after(function() send(nil, "SendMouseButton", at, kind, false) end)
	send(got, "SendMouseButton", at, kind, true)
	wait_for(seconds, function() end, 0)
	up()
	wait_for(1, got)
	off()
	if not came then fail(`the game has not seen {button}`) end
end

INPUT.wait_for, INPUT.at_path, INPUT.named = wait_for, at_path, named
function INPUT.stood() return stood end
function INPUT.awake() seen = os.clock() end -- while the other side had its part nobody looked at the clock here: that was no standstill
return INPUT
