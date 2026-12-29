--!nocheck
-- The player's half of the guest: prints every word into the app's log, runs the client's parts, and is the hand that clicks, holds keys and
-- types. Without a link of `live` it does nothing at all. In ReplicatedFirst, so it also hears a game that never finishes loading.
local RunService = game:GetService("RunService")
if RunService:IsStudio() then return end
local EncodingService, TeleportService = game:GetService("EncodingService"), game:GetService("TeleportService")
local folder = game:GetService("ReplicatedStorage"):WaitForChild("live")
local ask, tell = folder:WaitForChild("ask"), folder:WaitForChild("say")
local world = getfenv()

local INPUT, PLAY, VM, shot -- only when `live` plays: a normal player pays for nothing
local function begin()
	INPUT = require(script:WaitForChild("Input"))
	PLAY = require(script:WaitForChild("Play"))(print)
	INPUT.alive = function() tell:FireServer("alive") end
end

-- Bytecode to a function. What the agent's code may also call: key, press, mouse, click, type_text, `hand` for all else.
local function load(code)
	VM = VM or require(script:WaitForChild("VM"))
	local env = setmetatable({
		key = INPUT.key, press = INPUT.press, mouse = INPUT.mouse, type_text = INPUT.type,
		click = function(words) return INPUT.click("words", words, false, 30) end,
	}, { __index = function(_, k) return if k == "hand" then INPUT.hands() else world[k] end })
	return VM(buffer.tostring(EncodingService:Base64Decode(buffer.fromstring(code))), env)
end

local function tree(path)
	local out, room = {}, 400
	local function walk(x, deep)
		if room <= 0 then return end
		room -= 1
		local says = if x:IsA("ValueBase") then ` = {x.Value}` elseif x:IsA("TextLabel") or x:IsA("TextButton") or x:IsA("TextBox") then ` "{x.Text}"` else ""
		for k, v in x:GetAttributes() do says ..= ` {k}={v}` end
		local all = x:GetChildren()
		table.insert(out, `{string.rep("  ", deep)}{x.Name} : {x.ClassName}{says}`)
		local count = {}
		for _, c in all do
			local kind = c.Name .. "\0" .. c.ClassName
			count[kind] = (count[kind] or 0) + 1
			if count[kind] <= 5 then walk(c, deep + 1) end
		end
		for kind, n in count do
			if n > 5 then table.insert(out, `{string.rep("  ", deep + 1)}and {n - 5} more {string.match(kind, "^[^%z]*")}`) end
		end
	end
	for _, one in if path then { path } else { "Workspace", "PlayerGui" } do
		local x, why = INPUT.at_path(one)
		if not x then error(why, 0) end
		walk(x, 0)
	end
	if room <= 0 then table.insert(out, "... (400 things: name a path)") end
	return table.concat(out, "\n")
end

local ACTS = {
	key = function(...) return INPUT.key(...) end,
	click = function(...) return INPUT.click(...) end,
	type = function(...) return INPUT.type(...) end,
	mouse = function(...) return INPUT.mouse(...) end,
	press = function(...) return INPUT.press(...) end,
	tree = tree,
	-- `live` gives the window this size once this part has begun, and a call follows the job: there may be none for a moment
	size = function(wide, high, max)
		local want, is = Vector2.new(wide, high), nil
		if not INPUT.wait_for(max, function()
			is = workspace.CurrentCamera and workspace.CurrentCamera.ViewportSize
			return is == want
		end) then error(`the window did not take this size, it is {is and `{is.X} x {is.Y}`}`, 0) end
		task.wait() -- the first frame in it
		return `{wide} x {high}`
	end,
	back = function() if _G.live_back then _G.live_back() end end,
}

local last
ask.OnClientInvoke = function(p, values, call)
	if call ~= last then table.clear(PLAY.R) table.clear(PLAY.packed) end -- a new job
	last = call
	for k, v in values do PLAY.R[tonumber(k)] = PLAY.unpacked(v) end
	local good, text = PLAY.run(p, function(R, print)
		if p.kind == "client" then
			local ready = p["until"] and load(p["until"])(R, print, INPUT.onscreen)
			return load(p.code)(R, print, INPUT.onscreen), ready
		elseif p.kind == "shot" then
			shot = shot or require(script:WaitForChild("Shot"))
			return function() return shot(p.of) end
		end
		return function() return ACTS[p.act[1]](table.unpack(p.act, 2)) end
	end)
	return good, text, PLAY.packed[p.n]
end

tell.OnClientEvent:Connect(function(line, token)
	if not token then return print(line) end
	if not PLAY then begin() end
	pcall(TeleportService.SetTeleportSetting, TeleportService, "live", line)
	tell:FireServer(line)
end)
local fine, word = pcall(TeleportService.GetTeleportSetting, TeleportService, "live")
if fine and type(word) == "string" then
	begin()
	tell:FireServer(word) -- the server takes it only from one who came by a teleport of this game
end
