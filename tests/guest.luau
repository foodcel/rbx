-- `lune run tests/guest.luau`: the parts of the guest that need no Roblox: an answer's text, a time limit, the pieces of a line, the VM.
local fs, luau, serde, task, roblox = require("@lune/fs"), require("@lune/luau"), require("@lune/serde"), require("@lune/task"), require("@lune/roblox")
local game = {
	GetService = function(_, name)
		return if name == "HttpService" then { JSONEncode = function(_, v) return serde.encode("json", v) end } else {}
	end,
}
local env = setmetatable({ game = game, task = task, typeof = roblox and typeof, script = { Parent = { Input = "Input" } } }, { __index = getfenv and getfenv() or _G })
local clock, let_go = 0, 0
local INPUT = {
	wait_for = function(seconds, f)
		local till = os.clock() + seconds
		while not f() and os.clock() < till do task.wait() end
		return f()
	end,
	stood = function() return 0 end,
	awake = function() clock += 1 end,
	let_go = function() let_go += 1 end,
	frames = function() return function() return "3 frames" end end,
	onscreen = function() return true end,
}
env.require = function() return INPUT end
local function get(name) return luau.load(fs.readFile("guest/" .. name), { debugName = name, environment = env, injectGlobals = true })() end

local out = {}
local PLAY = get("play.luau")(function(line) table.insert(out, line) end)
local VM = get("vm.luau")
local bad = 0
local function is(what, got, want)
	if got == want then return end
	bad += 1
	print(`FAIL {what}\n  got  {string.format("%q", tostring(got))}\n  want {string.format("%q", tostring(want))}`)
end
local function has(what, got, want)
	if not string.find(got, want, 1, true) then is(what, got, want) end
end

-- A chunk as DESIGN.md writes it, once with loadstring's cousin and once through the VM
local function chunk(line, body) return `local R, print, onscreen = ... return function(...) {string.rep("\n", line - 1)}{body}\nend` end
local function plain(source, print) return luau.load(source, { debugName = "job", environment = env, injectGlobals = true })(PLAY.R, print, INPUT.onscreen) end
local function vm(source, print)
	local code = luau.compile(source, { optimizationLevel = 1, debugLevel = 1, coverageLevel = 0 })
	return VM(code, setmetatable({ extra = 7 }, { __index = env }))(PLAY.R, print, INPUT.onscreen)
end
for how, load in { server = plain, client = vm } do
	local n = 0
	local function run(body, more)
		n += 1
		local p = { n = n, max = 1, line = 5 }
		for k, v in more or {} do p[k] = v end
		return PLAY.run(p, function(_, print) return load(chunk(p.line, body), print), p["until"] and load(chunk(1, `return {p["until"]}`), print) end)
	end
	local function check(what, body, want, more)
		local good, text = run(body, more)
		is(`{how}: {what} is good`, good, true)
		is(`{how}: {what}`, text, want)
	end
	table.clear(PLAY.R)
	check("a text stands as it is", 'return "hello"', "hello")
	check("R", "return R[1], 2", '"hello", 2')
	check("prints come first", 'print("a", 1) print("b") return { x = { 1, 2 }, y = true }', 'a 1\nb\n{"x":[1,2],"y":true}')
	check("nothing", "", "")
	check("until", "return 5", "5", { ["until"] = "true" })
	check("measure", "return 5", "5\n3 frames", { measure = true })
	check("closures, loops, waits", [[
		local sum = 0
		local add = function(x) sum += x end
		for i = 1, 100 do add(i) end
		for _, v in { 5, 6 } do add(v) end
		for k, v in pairs({ a = 1 }) do add(v) end
		task.wait(0.02)
		local ok, why = pcall(error, "x", 0)
		local co = coroutine.wrap(function(...) for i = 1, 3 do coroutine.yield(i * ...) end end)
		return sum, ok, why, co(2), co(), string.format("%d", ("abc"):len()), `{sum}!`, if sum > 3 then 1 else 2]], '5062, false, "x", 2, 4, "3", "5062!", 1')
	local good, text = run('print("before")\nerror("oh no")')
	is(`{how}: an error is bad`, good, false)
	has(`{how}: an error has its line and what was printed`, text, "before\0")
	has(`{how}: an error's line`, text, ":6: oh no\0")
	is(`{how}: once`, select(2, string.gsub(text, ":6:", ":6:")) >= 1, true)
	good, text = run("local x\nlocal y = 1\nreturn x.y")
	has(`{how}: a nil's line`, text, ":7: attempt to index nil")
	good, text = run("return R.nothing.here()")
	has(`{how}: a nil in R`, text, ":5: attempt to index nil")
	good, text = run("error({ a = 1 })")
	has(`{how}: a table as an error`, text, '\0{"a":1}\0')
	good, text = run("return { ok = false, why = 3 }")
	is(`{how}: ok = false is bad`, good, false)
	good, text = run("while true do task.wait() end", { max = 0.1 })
	is(`{how}: a limit`, text, "\0not over after 0.1 s\0")
	PLAY.R.ticks = 0
	local before = let_go
	run("while true do R.ticks += 1 task.wait() end", { max = 0.1 })
	local ticks = PLAY.R.ticks
	task.wait(0.1)
	is(`{how}: a part whose time is up stands still`, PLAY.R.ticks, ticks)
	is(`{how}: and its keys are let go`, let_go - before >= 2, true)
	good, text = run("return 1", { max = 0.1, ["until"] = "R.x.y" })
	has(`{how}: until never`, text, "\0not true within 0.1 s: ")
	good, text = run("return 1", { max = 0.1, ["until"] = "false, 'no such words'" })
	is(`{how}: until never, and why`, text, "\0not true within 0.1 s: no such words\0")
	good, text = run("local a = 5 +")
	is(`{how}: broken code is bad`, good, false)
end

-- The VM against Luau itself: the same values, the same errors with the same lines. Each piece is there for the instructions it needs;
-- what the compiler can work out by itself tests nothing.
for what, body in {
	numbers = "local a, b = tonumber('7'), tonumber('-3') return a + b, a - b, a * b, a / b, a % b, a ^ b, a // b, a + 1, a - 1, a * 2, a / 2, a % 4, a ^ 2, a // 2, 1 - a, 9 / a, -a, #'abc'",
	truth = "local a, b, n = R.none == nil, R.none ~= nil, R.none return a and b, a and n, b and a, n or b, b or a, a and 5, b or 5, not a, not n, a == 1, a ~= 1, b == false, n == nil, 'x' == a",
	compares = "local out = {} for i = 1, 4 do for _, j in { 1, 2.5, 4 } do table.insert(out, `{i < j}{i <= j}{i > j}{i >= j}{i == j}{i ~= j}`) end end return table.concat(out, ' ')",
	texts = "local a, b = 'a', 5 return a .. b, a .. b .. a .. 1.5, `{a}-{b}`",
	tables = "local t = { 1, 2, 3, x = 1, ['a b'] = 2 } t[4], t.y, t['z'] = 4, 5, 6 local i = 2 t[i] += 10 t.x = nil return t, #t, t[i], t.y, t[5]",
	shapes = "local function f(v) return { a = 1, b = v, c = 'x' } end local p, q = f(1), f(2) p.a = 9 return p, q",
	lists = "local function f(...) return { ... }, { 0, ... }, select('#', ...), (...) end return f(1, nil, 3)",
	varargs = "local function f(a, ...) local x, y, z = ... return z, y, x, a, ... end return f(1, 2, 3, 4), (f(5, 6, 7)), { f(8) }",
	params = "local function f(a, b, c, d, e) return e, d, c, b, a end return { f(1, 2) }, { f(1, 2, 3, 4, 5, 6) }",
	upwards = "local n, list = 0, {} local function up() n += 1 return n end for i = 1, 3 do local k = i list[i] = function() k += i return k + up() end end return list[1](), list[1](), list[3](), n",
	shared = "local x = 1 local function set(v) x = v end local function get() return x end set(5) local a = get() x = 7 return a, get()",
	deeper = "local a = 1 local function f() return function() return function() a += 1 return a end end end return f()()(), f()()(), a",
	itself = "local function fib(n) if n < 2 then return n end return fib(n - 1) + fib(n - 2) end return fib(15)",
	loops = "local s = 0 for i = 10, 1, -3 do s = s * 10 + i end for i = 1, 0 do s = -1 end for i = 1, 3, 0 / 0 do s = -1 end local first = s while true do s += 1 if s > 11000 then break end end repeat s -= 1 until s < 10999 return first, s",
	walks = "local out = {} for k, v in { 5, 6 } do table.insert(out, k * v) end for i, v in ipairs({ 7, 8, nil, 9 }) do table.insert(out, v) end for k in pairs({ z = 1 }) do table.insert(out, k) end for w in string.gmatch('a b', '%a') do table.insert(out, w) end return out",
	three = "local out = {} for a, b, c in function(_, i) i = (i or 0) + 1 if i < 3 then return i, i * 2, i * 3 end end do table.insert(out, a + b + c) end return out",
	metas = "local C = {} C.__index = C C.__add = function(a, b) return a.v + b.v end C.__call = function(s, x) return s.v * x end C.__iter = function(s) return next, { s.v } end C.__lt = function(a, b) return a.v < b.v end function C.get(s) return s.v end local a, b, n = setmetatable({ v = 2 }, C), setmetatable({ v = 3 }, C), 0 for _, v in a do n += v end return a + b, a(5), a < b, a:get(), n",
	hidden = "local function first(meta) for _, v in setmetatable({ 1 }, meta) do return v end end local function iter(v) return function() return next, { v } end end return first({ __iter = iter(5), __metatable = {} }), first({ __iter = iter(6), __metatable = 'locked' }), first({ __metatable = { __iter = iter(7) } }), first(setmetatable({}, { __index = { __iter = iter(8) } })), first({ __iter = iter(9) }), first({})",
	sorts = "local t = { 3, 1, 2 } table.sort(t, function(a, b) return a > b end) return t",
	guarded = "return pcall(function(x) return x, 2 end, 1)",
	vectors = "local v = vector.create(1, 2, 3) return tostring(v + vector.create(1, 1, 1)), v.y",
	long = "local s = 0 " .. string.rep("s += 1 ", 300) .. "return s",
	["error: nil"] = "local t = {}\nreturn t.a.b",
	["error: deep"] = "local function f(x)\n\nerror('no ' .. x)\nend\nlocal function g() f(1) end\ng()",
	["error: guarded"] = "local ok, why = pcall(function()\nlocal x = 1 + {}\nend)\nreturn ok, why",
	["error: sum"] = "return 1 + nil",
	["error: call"] = "local x = 5\nx()",
	["error: for"] = "for i = 1, 'x' do end",
	["error: far down"] = string.rep("tostring(1)\n", 90) .. string.rep("for _ = 1, 1 do\ntostring(2)\nend\n", 200) .. "error('here')",
} do
	local function told(load)
		local good, text = PLAY.run({ n = 1, max = 5, line = 1 }, function(_, print) return load(chunk(1, body), print) end)
		text = string.gsub(text, '%[string \\?"job\\?"%]', "job") -- a guarded error has its place in the text; the traceback behind the last \0 is the game's
		return `{good} {string.match(text, "^%z[^%z]*") or text}`
	end
	is(`the VM: {what}`, told(vm), told(plain))
end

PLAY.packed[1] = nil
PLAY.run({ n = 1, max = 1 }, function() return function() return { 1, nil, 3, a = { b = "c" }, [vector.create(1, 2, 3)] = true } end end)
local back = PLAY.unpacked(PLAY.packed[1])
is("a value goes to the other side", `{back[1]} {back[2]} {back[3]} {back.a.b}`, "1 nil 3 c")

local text = "a|b%\n\1ä" .. string.rep("x", 2000)
PLAY.lines("TOKENTOK", 3, 4, "good", text)
local all = {}
for _, line in out do
	is("a line is short", #line < 900 and not string.find(line, "[%c\127-\255]"), true)
	local call, n, word, k, of, rest = string.match(line, "^TOKENTOK|(%d+)|(%d+)|(%a+)|(%d+)|(%d+)|(.*)$")
	is("a line's head", `{call} {n} {word} {of}`, `3 4 good {#out}`)
	all[tonumber(k)] = rest
end
is("the pieces make the text", (string.gsub(table.concat(all), "%%(%x%x)", function(h) return string.char(tonumber(h, 16)) end)), text)
-- A cancelled job never returns through its normal signal cleanup.
do
	local live = {}
	local signal = { Connect = function(_, f)
		live[f] = true
		return { Disconnect = function() live[f] = nil end }
	end }
	local services = {
		Players = { LocalPlayer = {} },
		RunService = { RenderStepped = signal, PreRender = signal },
		UserInputService = { InputBegan = signal, CreateVirtualInput = function()
			return { SendKey = function() end }
		end },
	}
	local globals = {}
	local its = setmetatable({
		_G = globals, workspace = { CurrentCamera = {} }, time = os.clock, Vector2 = roblox.Vector2,
		game = { GetService = function(_, name) return services[name] end },
		Enum = { KeyCode = { W = 1 }, UserInputType = {} }, task = task, script = env.script,
	}, { __index = env })
	local function load(name)
		return luau.load(fs.readFile("guest/" .. name .. ".luau"), { environment = its, injectGlobals = true })()
	end
	local input = load("input")
	its.require = function() return input end
	local play = load("play")(function() end)
	local function count()
		local n = 0
		for _ in live do n += 1 end
		return n
	end
	local ok, reason = play.run({ n = 1, max = 0.01 }, function()
		return function() input.key("W", 1) end
	end)
	is("the key times out", ok, false)
	has("the key was held", reason, "not over after")
	is("no frame hook survives a timeout", count(), 0)
	local turn = task.spawn(play.run, { n = 1, max = 5 }, function()
		return function() input.mouse(300, -40) end
	end)
	is("turn waits for the game", type(globals.live_mouse), "function")
	task.cancel(turn)
	play.stop()
	is("cancelled turn leaves no movement for a later frame", globals.live_mouse, nil)
	local function wait() return function() task.wait(5) end end
	for i = 1, 10 do
		local job = task.spawn(play.run, { n = i, max = 10, measure = true }, wait)
		if i == 1 then is("measurement is live", count(), 1) end
		task.cancel(job)
		play.stop()
	end
	is("no callback survives cancellation", count(), 0)
	local _, report = play.run({ n = 1, max = 1, measure = true }, function() return function() end end)
	has("normal measurement still completes", report, "frames of the player")
	is("normal measurement disconnects", count(), 0)
end
-- `onscreen` with words, on a screen made of tables: only what he sees counts, and else it says what there is.
do
	local screen = {}
	local function thing(class, name, text, visible)
		local o = { ClassName = class, Name = name, Text = text, ContentText = text, TextTransparency = 0, Visible = visible, Active = false, BackgroundTransparency = 1,
			ZIndex = 1, AbsolutePosition = roblox.Vector2.new(), AbsoluteSize = roblox.Vector2.new(10, 10) }
		function o:IsA(what) return what == class or what == "GuiObject" or what == "GuiButton" and class == "TextButton" end
		function o:GetFullName() return "Players.him.PlayerGui." .. name end
		function o:IsDescendantOf() return false end
		function o:GetChildren() return {} end
		function o:FindFirstAncestorWhichIsA() return nil end
		return o
	end
	local gui = { GetDescendants = function() return screen end, GetChildren = function() return screen end, GetGuiObjectsAtPosition = function() return screen end }
	local services = {
		Players = { LocalPlayer = { PlayerGui = gui } },
		GuiService = { GetGuiInset = function() return roblox.Vector2.new() end },
		RunService = { PreRender = { Wait = function() end } },
	}
	local clock = 0
	local its = setmetatable({ time = function() return clock end, task = task, typeof = function(v) return type(v) end,
		game = { GetService = function(_, name) return services[name] end }, Enum = { UserInputType = {} } }, { __index = env })
	local input = luau.load(fs.readFile("guest/input.luau"), { environment = its, injectGlobals = true })()
	screen = { thing("TextLabel", "Old", "You got  a Gift from A", false), thing("TextLabel", "Wave", "Wave 1", true) }
	is("words he sees, whatever their case", input.onscreen("wave 1"), true)
	local yes, why = input.onscreen("you got a gift")
	is("hidden words", `{yes} {why}`, "false PlayerGui.Old: PlayerGui.Old.Visible is false")
	yes, why = input.onscreen("Wave 12")
	is("no such words", `{yes} {why}`, 'false no "Wave 12" on the screen. There is: "Wave 1"')
	table.insert(screen, thing("TextLabel", "New", "You got a gift from B", true))
	is("one that is hidden, one that is not", input.onscreen("You got a gift"), true)
	-- An `until` asks in each frame: what else is there is read anew after a second, not each time
	clock = 0.5
	yes, why = input.onscreen("Wave 12")
	is("the same words again, at once", why, 'no "Wave 12" on the screen. There is: "Wave 1"')
	clock = 2
	yes, why = input.onscreen("Wave 12")
	is("the same words, later", why, 'no "Wave 12" on the screen. There is: "Wave 1", "You got a gift from B"')
	-- Under Roblox's loading screen the game goes on: a button that has gone when it lifts was not clicked
	local function under(gone_at)
		local start, mouse = clock, roblox.Vector2.new()
		local function pass(s) clock += s or 1 / 60 if clock - start > gone_at then screen = { thing("TextLabel", "Wave", "Wave 1", true) } end end
		screen = { thing("TextButton", "Go", "Go", true) }
		its.os = { clock = function() return clock end }
		its.task, its.workspace = { wait = pass }, { CurrentCamera = { ViewportSize = roblox.Vector2.new(1280, 720) } }
		services.RunService = { PreRender = { Wait = function() pass() end }, RenderStepped = { Connect = function() return { Disconnect = function() end } end } }
		services.UserInputService = { GetMouseLocation = function() return mouse end, CreateVirtualInput = function() return { SendMousePosition = function(_, at)
			if clock - start < 1 then error("position (5.0, 5.0) hits CoreGUI.") end
			mouse = at
		end } end }
		local fresh = luau.load(fs.readFile("guest/input.luau"), { environment = its, injectGlobals = true })()
		local ok, said = pcall(fresh.click, "words", "Go", true, 30)
		return `{ok} {said}`
	end
	is("a button under the loading screen", under(math.huge), "true ")
	has("a button that has gone under it", under(0.5), 'no button says "Go"')
end
-- Roblox's loading screen still lies over a game that runs already: a press waits for it, but not for ever.
do
	local now, lid, presses, begun = 0, 1, 0, nil
	local hand = { SendMouseButton = function(_, _, kind, down)
		if now < lid then error("VirtualInput::SendMouseButton: position (640.0, 360.0) hits CoreGUI.") end
		if down then presses += 1 begun({ UserInputType = kind }) end
	end }
	local services = {
		Players = { LocalPlayer = {} },
		UserInputService = { CreateVirtualInput = function() return hand end, InputBegan = { Connect = function(_, f) begun = f return { Disconnect = function() end } end } },
		RunService = { PreRender = { Wait = function() now += 0.1 end }, RenderStepped = { Connect = function() return { Disconnect = function() end } end } },
	}
	local its = setmetatable({ time = function() return now end, task = { wait = function() now += 0.1 end }, Enum = { UserInputType = { MouseButton1 = 1 } },
		workspace = { CurrentCamera = { ViewportSize = roblox.Vector2.new(1280, 720) } }, game = { GetService = function(_, name) return services[name] end } }, { __index = env })
	local function press()
		local input = luau.load(fs.readFile("guest/input.luau"), { environment = its, injectGlobals = true })()
		local ok, why = pcall(input.press, "MouseButton1", 0)
		return `{ok} {presses} {why or ""}`
	end
	is("a press under the loading screen", press(), "true 1 ")
	now, lid = 0, math.huge
	has("a press under the chat", press(), "something of Roblox's own lies over it")
end
-- The server's half, with a game around it that only writes down what it is asked. Roblox's yes to the ear takes a while.
do
	local function signal() local all = {} return { Connect = function(_, f) table.insert(all, f) end, fire = function(...) for _, f in all do f(...) end end } end
	local joins, leaves, words, logged, hear = signal(), signal(), signal(), signal(), nil
	local said, order, listens, backs = {}, {}, 0, 0
	local me = { UserId = 5, GetJoinData = function() return { LaunchData = "live-TOKENTOK" } end }
	local folder = {
		say = { FireClient = function(_, _, line, asks) table.insert(if asks then order else said, if asks then "asked" else line) end, OnServerEvent = words },
		ask = { InvokeClient = function(_, _, p)
			if p.kind == "shot" and p.of[1] == "Workspace.Missing" then return false, "\0no Workspace.Missing\0" end
			if p.act and p.act[1] == "back" then
				backs += 1
				task.defer(logged.fire, "Shop:4: nil", 2) -- Roblox may tell us of an error later, too
			end
			return true, if p.kind == "shot" then `\{"held":{#p.of > 0}}` elseif p.act[1] == "back" then "" else table.concat(p.act, " ")
		end },
	}
	local services = {
		RunService = { IsStudio = function() return false end },
		HttpService = { JSONDecode = function(_, s) return serde.decode("json", s) end },
		EncodingService = { Base64Decode = function(_, b) return b end, DecompressBuffer = function(_, b) return b end },
		LogService = { MessageOut = logged, GetLogHistory = function() return {} end },
		MessagingService = { SubscribeAsync = function(_, _, f)
			listens += 1
			if listens == 1 then error("not yet") end
			task.wait(0.3)
			hear = f
			table.insert(order, "hears")
		end },
		Players = { PlayerAdded = joins, PlayerRemoving = leaves, GetPlayers = function() return {} end, CharacterAutoLoads = false },
		ReplicatedStorage = { WaitForChild = function() return folder end },
	}
	local quick = setmetatable({ wait = function(s) return task.wait(math.min(s or 0, 0.3)) end }, { __index = task })
	local its = setmetatable({
		game = { JobId = "job", PlaceId = 9, PlaceVersion = 7, GetService = function(_, name) return services[name] end },
		Enum = { MessageType = { MessageWarning = 1, MessageError = 2 }, CompressionAlgorithm = {} }, task = quick, buffer = buffer,
		loadstring = function(source) return luau.load(source, { debugName = "job" }) end,
		script = { Input = "Input", Play = "Play" },
		require = function(what) return if what == "Input" then INPUT else get("play.luau") end,
	}, { __index = env })
	luau.load(fs.readFile("guest/server.luau"), { debugName = "server", environment = its, injectGlobals = true })()
	task.spawn(joins.fire, me)
	task.wait(1) -- his side is still loading, and has said nothing
	is("the ear is open before his side has loaded", table.concat(order, " "), "asked hears")
	task.spawn(words.fire, me, "TOKENTOK")
	task.wait(0.1)
	is("then hello comes at once", said[#said], "TOKENTOK|0|0|hello|1|1|job 9 7 5")
	is("one ear", listens, 2)
	table.clear(said)
	local parts = { { n = 1, kind = "wait", seconds = 0, max = 1 }, { n = 2, kind = "act", act = { "size", 8, 4 }, max = 1 }, { n = 3, kind = "shot", of = { "Workspace" }, max = 5 }, { n = 4, kind = "wait", seconds = 0, max = 1 } }
	hear({ Data = "job|TOKENTOK|1|1/1|" .. serde.encode("json", { parts = parts }) })
	task.wait(0.3)
	local function heads() local out = {} for _, l in said do table.insert(out, (string.gsub(string.gsub(l, "^TOKENTOK|1|", ""), "|1|1|", " "))) end return table.concat(out, ", ") end
	is("only a picture waits for us", heads(), "0|got , 1|begins , 1|good , 2|begins , 2|good size 8 4, 3|begins , 3|look {\"held\":true}")
	table.clear(said)
	hear({ Data = "job|TOKENTOK|1|over|3 " })
	task.wait(0.2)
	is("and goes on after it, and an error of part 3 stands before part 4", heads(), "3|good , TOKENTOK|0|0|server error: Shop:4: nil, 4|begins , 4|good , 0|end good")
	-- Without a turned camera only a picture that something follows waits. `wait` is also what `noerrors`, `log` and `stop` are in here
	local plain, act, rest = { n = 1, kind = "shot", of = {}, max = 5 }, { n = 2, kind = "act", act = { "key", "W" }, max = 1 }, { n = 2, kind = "wait", seconds = 0, max = 1 }
	local function after(call, ...)
		table.clear(said)
		hear({ Data = `job|TOKENTOK|{call}|1/1|` .. serde.encode("json", { parts = { ... } }) })
		task.wait(0.3)
		return (string.gsub(heads(), `TOKENTOK|{call}|`, ""))
	end
	is("the last picture waits for nobody", after(2, plain, rest), "0|got , 1|begins , 1|look {\"held\":false}, 1|good , 2|begins , 2|good , 0|end good")
	is("one before a key does", after(3, plain, act), "0|got , 1|begins , 1|look {\"held\":false}")
	hear({ Data = "job|TOKENTOK|3|over|1 " })
	task.wait(0.2)
	is("the camera is asked back only where it was taken", `{backs} {string.sub(heads(), -8)}`, "1 end good")
	local missing = { n = 1, kind = "shot", of = { "Workspace.Missing" }, max = 5 }
	is("a failed shot stops the job before trailing parts", after(4, missing, rest), "0|got , 1|begins , 1|bad %00no Workspace.Missing%00, 0|end bad")
	has("a condition of the server says why not", after(5, { n = 1, kind = "server", code = "", ["until"] = "false, 'closed'", line = 1, max = 0.1 }), "not true within 0.1 s: closed")
	-- A second call must not replace the client's own R with an older or incomplete copy.
	folder.ask.InvokeClient = function(_, _, p, values)
		if p.n == 2 then
			is("the server value arrives", values["1"], 42)
			return true, "", { n = 1, k = { "x" }, v = { 5 } }
		end
		is("no overwrite of the client's R", next(values), nil)
		return true, ""
	end
	after(6, { n = 1, kind = "server", code = "return 42", line = 1, max = 1 }, act, { n = 3, kind = "client", max = 1 })
	has("the second client part ran", heads(), "3|good")
end

-- Each view samples 49 rays twice. A perfect first view wins, but a blocked one must lose.
do
	local V, C = roblox.Vector3, roblox.CFrame
	local hits, blocked = 0, 0
	local function empty() return {} end
	local world = {
		CurrentCamera = { ViewportSize = { X = 1280, Y = 720 }, FieldOfView = 70 },
		GetDescendants = empty,
		Raycast = function()
			hits += 1
			if hits <= blocked and hits % 2 == 0 then return { Distance = 1, Instance = { Transparency = 0 } } end
			return { Distance = 4 }
		end,
	}
	local box = {
		CFrame = C.identity, Size = V.new(4, 4, 4), Transparency = 0,
		Parent = { FindFirstChildOfClass = function() end },
		IsA = function(_, class) return class == "BasePart" or class == "PVInstance" end,
		FindFirstAncestorWhichIsA = function() end, IsDescendantOf = function() return true end,
		GetDescendants = empty, GetChildren = empty, GetPivot = function() return C.identity end,
	}
	local services = {
		IsRunning = function() return true end, IsClient = function() return false end,
		JSONEncode = function(_, value) return value end,
	}
	local scene = {
		game = { GetService = function() return services end }, script = { Parent = {} },
		require = function() return { at_path = function(p) if p == "Workspace.Missing" then return nil, "no " .. p end return box end } end, workspace = world,
		Vector3 = V, CFrame = C, Enum = roblox.Enum, RaycastParams = { new = empty },
	}
	local shot = luau.load(fs.readFile("guest/shot.luau"), { environment = scene, injectGlobals = true })()
	for _, skip in { 0, 98 } do
		hits, blocked = 0, skip
		local result = shot({ "Workspace.Box" })
		is("find a clear view", result.error or result.say, "; Workspace.Box 100 % in view")
		is("rays through the best view", hits, skip + 98)
	end
	local fine, err = pcall(shot, { "Workspace.Missing" })
	is("missing target throws instead of returning ok", `{fine} {err}`, "false no Workspace.Missing")
	local saved_desc, saved_ray = world.GetDescendants, world.Raycast
	box.CanQuery = false
	world.GetDescendants = function() return { box } end
	world.Raycast = function() error("ray failed", 0) end
	fine, err = pcall(shot, { "Workspace.Box" })
	world.GetDescendants, world.Raycast = saved_desc, saved_ray
	is("error during aim throws and restores CanQuery", `{fine} {box.CanQuery} {err}`, "false false ray failed")
end

print(if bad == 0 then "ok: the guest" else `{bad} wrong`)
require("@lune/process").exit(if bad == 0 then 0 else 1) -- else Lune can wait for ever for a thread that was cancelled
