--!nocheck
-- Runs one part of a job on either side of the game, and turns what it gives back into text. From kit's play.luau, without Studio.
-- require(Play)(say) gives { R, packed, run, unpacked }: `say(call, n, word, text)` writes one of our lines.
local HttpService = game:GetService("HttpService")
local INPUT = require(script.Parent.Input)
local wait_for = INPUT.wait_for

-- Never a byte that is not UTF-8. Never a zero: it stands between our own words.
local function safe(s)
	s = string.gsub(s, "\0", "\\0")
	return utf8.len(s) and s or (string.gsub(s, "[\128-\255]", function(c) return string.format("\\x%02X", string.byte(c)) end))
end

local function words(v)
	local good, s = pcall(tostring, v)
	return safe(if good then s else `<its __tostring fails: {typeof(v)}>`)
end

-- An answer is there to be read: 20,000 letters of one thing are plenty, and each 800 are a line of the log. `of`: how many there were.
local MOST = 20000
local function cut(s, of)
	local at = MOST
	if #s <= at and of == nil or of and of <= at then return s end
	while string.byte(s, at + 1) and bit32.band(string.byte(s, at + 1), 0xC0) == 0x80 do at -= 1 end -- not in the middle of a letter
	return `{string.sub(s, 1, at)}... (cut: the first {at} of {of or #s} letters)`
end

-- One value as JSON, and what JSON does not know in the game's own words. Tables that share tables would grow without end, so it stops
-- after `left` things.
local left = 0
local function show(v, seen)
	left -= 1
	local t = typeof(v)
	if t == "nil" then return "null" end
	if t == "boolean" or t == "number" then return tostring(v) end
	if t == "string" then return HttpService:JSONEncode(safe(v)) end
	if t == "Instance" then return HttpService:JSONEncode(safe(v:GetFullName())) end
	if t ~= "table" then return HttpService:JSONEncode(words(v)) end
	if seen[v] then return '"<itself>"' end
	seen[v] = true
	local out, count = {}, 0
	for _ in next, v do count += 1 end
	local list = count > 0
	for i = 1, count do list = list and rawget(v, i) ~= nil end
	for i = 1, if list then count else 0 do
		if left <= 0 then break end
		out[i] = show(rawget(v, i), seen)
	end
	for k, x in next, if list then {} else v do
		if left <= 0 then break end
		table.insert(out, HttpService:JSONEncode(if typeof(k) == "Instance" then safe(k:GetFullName()) else words(k)) .. ":" .. show(x, seen))
	end
	if not list then table.sort(out) end
	if #out < count then table.insert(out, "...") end
	seen[v] = nil
	return (if list then "[" else "{") .. table.concat(out, ",") .. (if list then "]" else "}")
end

-- A value on its way to the other side: each table as its keys and its values, because Roblox drops the rest of a list with a hole and the
-- names in a list. `lost` counts what can not travel at all.
local lost = 0
local function pack(v, seen, deep)
	left -= 1
	local t = type(v)
	if t == "function" or t == "thread" or left < 0 or t == "table" and (seen[v] or deep >= 100) then
		lost += 1
		return nil
	end
	if t ~= "table" then return v end
	seen[v] = true
	local keys, values = {}, {}
	for k, x in next, v do
		local key, value = pack(k, seen, deep + 1), pack(x, seen, deep + 1)
		if key ~= nil and value ~= nil then
			table.insert(keys, key)
			table.insert(values, value)
		end
		if left <= 0 then break end
	end
	seen[v] = nil
	return { n = #keys, k = keys, v = values }
end
local function unpacked(v)
	if type(v) ~= "table" then return v end
	local out = {}
	for i = 1, v.n do
		local k = unpacked(v.k[i])
		if k ~= nil then out[k] = unpacked(v.v[i]) end
	end
	return out
end

return function(say)
	local PLAY = { R = {}, packed = {}, unpacked = unpacked, safe = safe }
	local said, size, now = {}, 0, nil -- what the part that runs now has printed

	-- Ends what still runs: a part whose time is up, or one that a `stop` has left behind. No key stays down.
	-- Each server player measures independently. A cancelled job never reaches frames().
	local busy, disconnect
	function PLAY.stop()
		if disconnect then disconnect() disconnect = nil end
		if busy then pcall(task.cancel, busy) end
		busy = nil
		INPUT.let_go()
	end

	local function printer(p) -- what a part prints when it is long over is not the next one's: it stands in the log only
		return function(...)
			local out = table.pack(...)
			for i = 1, out.n do out[i] = words(out[i]) end
			local line = table.concat(out, " ")
			if p == now then
				if size <= MOST then table.insert(said, line) end
				size += #line + 1
			end
			print(line)
		end
	end
	local function prints() return cut(table.concat(said, "\n"), size) end

	-- What a part gives back, as the answer shows it: its prints, then its values. One text alone stands there as it is.
	local function whole(v)
		local out = if #said > 0 then { prints() } else {}
		left = 20000
		if v.n == 1 and type(v[1]) == "string" and v[1] ~= "" then
			table.insert(out, cut(safe(v[1])))
		elseif v.n > 0 then
			local all = {}
			for i = 1, v.n do all[i] = show(v[i], {}) end
			table.insert(out, cut(table.concat(all, ", ")))
		end
		return table.concat(out, "\n")
	end

	-- Runs one part with its time limit: is it right, what it says. Its value is then R[n]. `code` and `ready` (its `until`, or nil) are made
	-- by the caller from (R, print).
	function PLAY.run(p, make)
		PLAY.stop()
		local over, good, text, why, thread = false, false, "", nil, nil
		now, size = p, 0
		table.clear(said)
		INPUT.awake()
		local before = INPUT.stood()
		local fine, code, ready = pcall(make, PLAY.R, printer(p))
		if not fine then return false, `\0{safe(tostring(code))}\0` end
		local met = not ready
		local frames
		if p.measure then frames, disconnect = INPUT.frames() end
		local function go()
			while not met do
				local ran, v, more = pcall(ready) -- an error in it counts as not yet, and `onscreen` says why not
				met, why = ran and v, if ran then more else v
				if not met then task.wait(1 / 60) end -- in each of 240 frames a second a heavy look would hold up what it waits for
			end
			local v
			good, text = xpcall(function()
				v = table.pack(code())
				if type(v[1]) == "table" and rawget(v[1], "ok") == false then error(v[1], 0) end -- so many checks end like this
				return whole(v)
			end, function(e)
				left = 20000
				return `{prints()}\0{cut(if type(e) == "string" then safe(e) else show(e, {}))}\0{cut(safe(debug.traceback(nil, 2)))}`
			end)
			if good then
				PLAY.R[p.n], left, lost = if v.n > 1 then v else v[1], 20000, 0
				PLAY.packed[p.n] = pack(PLAY.R[p.n], {}, 0)
				if lost > 0 then text = `(on the other side R[{p.n}] lacks {lost} of its things: a function, a table inside itself or 100 deep, or more than 20,000 things)\n{text}` end
			end
			over = true
		end
		wait_for(p.max, function() -- what it does before its first wait counts, too
			if not thread then
				thread = task.spawn(go)
				busy = thread
			end
			return over
		end, 0)
		local measured = frames and frames() -- also of a part that failed, or it would go on
		if now == p then disconnect, now = nil, nil end
		if over and good and measured then text ..= (if text == "" then "" else "\n") .. measured end
		if busy == thread then
			if over then busy = nil else PLAY.stop() end
		end
		if over then return good, text end
		why = if why == nil then "" else ": " .. string.gsub(words(why), "^[^:]*:%d+: ", "")
		local still = INPUT.stood() - before
		local more = if still < 1 then "" else `, and the game stood still for {still // 1} s more`
		return false, prints() .. "\0" .. (if met then `not over after {p.max} s{more}` else `not true within {p.max} s{more}{why}`) .. "\0"
	end

	-- The log cuts a line at about 940 letters, so ours have 800; a sign that could break a line is `%0A`.
	function PLAY.lines(token, call, n, word, text)
		text = string.gsub(text, "[%%%c\127-\255]", function(c) return string.format("%%%02X", string.byte(c)) end)
		local of = math.max(1, math.ceil(#text / 800))
		for k = 1, of do
			say(`{token}|{call}|{n}|{word}|{k}|{of}|{string.sub(text, k * 800 - 799, k * 800)}`)
		end
	end
	return PLAY
end
