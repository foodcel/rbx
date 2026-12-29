--!nocheck
-- The server's half of the guest: hears `live` over MessagingService, goes through a job's parts in their order, and sends every word to the
-- player's side, whose log `live` reads. Only for players who came by a link of `live` (docs/DESIGN.md); without one it does nothing at all.
-- Several of them may be in one server: each has his own token, his own job, his own results.
local RunService = game:GetService("RunService")
if RunService:IsStudio() then return end
local EncodingService, HttpService, LogService = game:GetService("EncodingService"), game:GetService("HttpService"), game:GetService("LogService")
local MessagingService, Players, ReplicatedStorage = game:GetService("MessagingService"), game:GetService("Players"), game:GetService("ReplicatedStorage")
local loadstring = loadstring

local INPUT, Play = require(script.Input), require(script.Play)
local folder = ReplicatedStorage:WaitForChild("live")
local BACK = { n = 0, kind = "act", act = { "back" }, max = 5 } -- the camera is the game's again

local guests = {} -- [player]
local function each(f)
	for _, g in guests do f(g) end
end
INPUT.alive = function() each(function(g) g.say(0, "alive") end) end

local function make(R, p, me)
	return function(_, print)
		local function chunk(body)
			local f, wrong = loadstring(`local R, print, onscreen, player = ... return function(...) {string.rep("\n", p.line - 1)}{body}\nend`, "job")
			if not f then error(wrong, 0) end
			return f(R, print, INPUT.onscreen, me)
		end
		return chunk(p.code), p["until"] and chunk(`return {p["until"]}`)
	end
end

local function guest(me, token)
	local call = 0
	local PLAY = Play(function(line) folder.say:FireClient(me, line) end)
	local G = { token = token, lives = false } -- `lives`: his side has said something
	local function say(n, word, text) PLAY.lines(token, call, n, word, text or "") end
	G.say, G.safe = say, PLAY.safe
	function G.tell(word, text) PLAY.lines(token, 0, 0, word, text) end

	local over = {} -- [n]: `live` has taken this picture ("") or why not
	local job -- the thread of the running one

	-- Asks the player's side. good, text
	local function client(p)
		local got
		task.spawn(function()
			local values = {}
			for k, v in PLAY.packed do values[tostring(k)] = v end
			got = table.pack(pcall(folder.ask.InvokeClient, folder.ask, me, p, values, call))
		end)
		repeat G.lives = false until not INPUT.wait_for(p.max + 10, function() return got or G.lives end) or got
		if not got then return false, "\0the player's side does not answer any more: does its code run for ever without a task.wait()?\0" end
		if not got[1] then return false, "\0the player's side broke off: " .. PLAY.safe(tostring(got[2])) .. "\0" end
		table.clear(PLAY.packed) -- delivered: sending these again would undo edits to R on the client
		PLAY.R[p.n] = PLAY.unpacked(got[4])
		return got[2], got[3]
	end

	local function play(parts)
		local stands, all = Players.CharacterAutoLoads, true
		local works = 0 -- the last part that does anything in the game
		for i, p in parts do if p.kind ~= "wait" then works = i end end
		for i, p in parts do
			if p.stand and stands then -- a game may spawn nobody, for ever: that is asked for once
				stands = INPUT.wait_for(5, function() return me.Character and me.Character:IsDescendantOf(workspace) end)
			end
			if p.kind == "wait" then task.wait() end -- an error of the part before may still be on its way to us, and `noerrors` judges at this word
			say(p.n, "begins")
			local good, text = true, ""
			if p.kind == "server" then
				good, text = PLAY.run(p, make(PLAY.R, p, me))
			elseif p.kind == "wait" then
				INPUT.wait_for(math.max(p.seconds, 0.001), function() end, 0)
			elseif p.kind == "shot" then
				good, text = client(p)
				if good then
					say(p.n, "look", text)
					local held = string.find(text, '"held":true', 1, true)
					if held or i < works then -- else nothing of ours changes what he sees, and a message takes up to a second
						INPUT.wait_for(p.max, function() return over[p.n] end)
						if held then client(BACK) end
						local why = over[p.n] or "nobody took the picture"
						good, text = why == "", if why == "" then "" else `\0{why}\0`
					else
						text = ""
					end
				end
			else
				good, text = client(p)
			end
			say(p.n, if good then "good" else "bad", text)
			if not good and not p.try then
				all = false
				break
			end
		end
		say(0, "end", if all then "good" else "bad")
		job = nil
	end

	local function stop()
		if job then pcall(task.cancel, job) end
		job = nil
		PLAY.stop()
	end
	G.stop = stop

	local pieces = {} -- [call] = { [k] = piece }
	function G.hear(n, word, rest)
		if word == "over" and n == call then
			local part, why = string.match(rest, "^(%d+) ?(.*)$")
			over[tonumber(part)] = why
		elseif word == "stop" then
			if not job or n ~= call then return end
			stop()
			client(BACK)
			say(0, "end", "bad")
		elseif n > call or pieces[n] then
			local k, of = string.match(word, "^(%d+)/(%d+)$")
			if not k then return end
			local mine = pieces[n] or {}
			pieces[n] = mine
			mine[tonumber(k)] = rest
			for i = 1, tonumber(of) do if not mine[i] then return end end
			pieces = {}
			stop()
			call, over = n, {}
			table.clear(PLAY.R)
			table.clear(PLAY.packed)
			say(0, "got")
			local fine, parts = pcall(function()
				local zipped = EncodingService:Base64Decode(buffer.fromstring(table.concat(mine)))
				return HttpService:JSONDecode(buffer.tostring(EncodingService:DecompressBuffer(zipped, Enum.CompressionAlgorithm.Zstd))).parts
			end)
			if not fine then
				say(0, "bad", `\0the job did not arrive whole: {parts}\0`)
				return say(0, "end", "bad")
			end
			job = task.spawn(play, parts)
		end
	end
	return G
end

local function hear(message)
	local id, to, n, word, rest = string.match(tostring(message.Data), "^([^|]+)|([^|]+)|(%d+)|([^|]+)|(.*)$")
	if id ~= game.JobId then return end
	each(function(g) if g.token == to then g.hear(tonumber(n), word, rest) end end)
end

local KINDS = { [Enum.MessageType.MessageWarning] = "warning", [Enum.MessageType.MessageError] = "error" }
local function log(g, text, kind)
	if KINDS[kind] then g.tell("server", `{KINDS[kind]}: {g.safe(text)}`) end
end

-- One ear for all guests, opened as soon as the first of them has joined: his side still loads then, so nobody waits for Roblox's yes.
local hears -- nil: nobody needed it yet
local function listen()
	if hears ~= nil then return end
	hears = false
	LogService.MessageOut:Connect(function(text, kind) each(function(one) log(one, text, kind) end) end)
	while true do
		local fine, why = pcall(MessagingService.SubscribeAsync, MessagingService, "live", hear)
		if fine then break end
		each(function(one) one.tell("server", `warning: live: no messages yet: {why}`) end)
		task.wait(3)
	end
	hears = true
end
local function begin(plr, word)
	local g = guest(plr, word)
	guests[plr] = g
	for _, row in LogService:GetLogHistory() do log(g, row.message, row.messageType) end
	task.spawn(listen) -- he came by a teleport: no link has said it
	while not hears do task.wait() end
	if guests[plr] == g then g.tell("hello", `{game.JobId} {game.PlaceId} {game.PlaceVersion} {plr.UserId}`) end
end

-- His link names the token; behind a teleport inside the game it is his own side that still knows it.
folder.say.OnServerEvent:Connect(function(plr, word)
	local g = guests[plr]
	if g then
		g.lives = true
		if word == "alive" then g.say(0, "alive") end
	elseif type(word) == "string" and string.match(word, "^%w+$") and #word == 8 then
		local join = plr:GetJoinData()
		if join.LaunchData == "live-" .. word or join.SourceGameId == game.GameId then begin(plr, word) end
	end
end)
Players.PlayerRemoving:Connect(function(plr)
	if guests[plr] then guests[plr].stop() end
	guests[plr] = nil
end)
local function on(plr)
	local word = string.match(plr:GetJoinData().LaunchData or "", "^live%-(%w+)$")
	if not word or #word ~= 8 then return end
	folder.say:FireClient(plr, word, true)
	listen()
end
Players.PlayerAdded:Connect(on)
for _, plr in Players:GetPlayers() do task.spawn(on, plr) end
