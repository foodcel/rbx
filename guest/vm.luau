--!nocheck
-- Runs Luau bytecode on the player's side, where a published game has no `loadstring`. require(VM)(bytecode, env) gives the chunk as a function.
-- The one idea: each instruction becomes a small Luau function once, with its registers and constants inside. A run then only calls them, a
-- straight piece of code at a time: nothing is decoded or looked up again. The bytecode is what src/luau.rs makes (optimization 1, debug 1).
local create, move, pack, unpack, clone = table.create, table.move, table.pack, table.unpack, table.clone
local band, shift, info, sub = bit32.band, bit32.rshift, debug.info, string.sub
local HERE = info(1, "s") .. ":"

-- By opcode, from 0. `+`: a second word follows it (AUX).
local NAMES = {}
for name in string.gmatch([[NOP BREAK LOADNIL LOADB LOADN LOADK MOVE GETGLOBAL+ SETGLOBAL+ GETUPVAL SETUPVAL CLOSEUPVALS GETIMPORT+ GETTABLE SETTABLE
	GETTABLEKS+ SETTABLEKS+ GETTABLEN SETTABLEN NEWCLOSURE NAMECALL+ CALL RETURN JUMP JUMPBACK JUMPIF JUMPIFNOT JUMPIFEQ+ JUMPIFLE+ JUMPIFLT+
	JUMPIFNOTEQ+ JUMPIFNOTLE+ JUMPIFNOTLT+ ADD SUB MUL DIV MOD POW ADDK SUBK MULK DIVK MODK POWK AND OR ANDK ORK CONCAT NOT MINUS LENGTH NEWTABLE+
	DUPTABLE SETLIST+ FORNPREP FORNLOOP FORGLOOP+ FORGPREP_INEXT FASTCALL3+ FORGPREP_NEXT DEP GETVARARGS DUPCLOSURE PREPVARARGS LOADKX+ JUMPX
	FASTCALL COVERAGE CAPTURE SUBRK DIVRK FASTCALL1 FASTCALL2+ FASTCALL2K+ FORGPREP JUMPXEQKNIL+ JUMPXEQKB+ JUMPXEQKN+ JUMPXEQKS+ IDIV IDIVK
	GETUDATAKS+ SETUDATAKS+ NAMECALLUDATA+ NEWCLASSMEMBER+ CALLFB+ CMPPROTO+ FASTPCALL]], "%S+") do
	table.insert(NAMES, name)
end

-- A frame `s` holds register A at A + 1. Behind them, for the few functions that need it: the last of an open list of values, its `...`, and
-- the registers that a function made in it still shares.
local TOP, MORE, OPEN = 0, -1, -2

local where = setmetatable({}, { __mode = "k" }) -- [one of our small functions] = the agent's line
local direct -- the function that our code calls right now: only one that the game calls needs to guard its errors

-- An error with the agent's own line, once, and without our own place in front of it.
local function told(e)
	if type(e) ~= "string" or sub(e, 1, 4) == "job:" then return e end
	local level, line = 2, nil
	while not line do
		local f = info(level, "f")
		if not f then break end
		line, level = where[f], level + 1
	end
	if sub(e, 1, #HERE) == HERE then e = string.gsub(sub(e, #HERE + 1), "^%d+: ", "") end
	return `job:{line or "?"}: {e}`
end
local function finish(good, ...)
	if good then return ... end
	error((...), 0)
end

-- ---- instructions: each gives the function that does it. `s` the frame, `u` what it has from outside

local OPS = {
	LOADNIL = function(a) return function(s) s[a] = nil end end,
	LOADK = function(a, _, _, k) return function(s) s[a] = k end end,
	MOVE = function(a, b) return function(s) s[a] = s[b] end end,
	GETTABLE = function(a, b, c) return function(s) s[a] = s[b][s[c]] end end,
	SETTABLE = function(a, b, c) return function(s) s[b][s[c]] = s[a] end end,
	GETTABLEKS = function(a, b, _, k) return function(s) s[a] = s[b][k] end end,
	SETTABLEKS = function(a, b, _, k) return function(s) s[b][k] = s[a] end end,
	GETTABLEN = function(a, b, c) return function(s) s[a] = s[b][c] end end,
	SETTABLEN = function(a, b, c) return function(s) s[b][c] = s[a] end end,
	NAMECALL = function(a, b, _, k)
		local me = a + 1
		return function(s)
			local x = s[b]
			s[me] = x
			s[a] = x[k]
		end
	end,
	ADD = function(a, b, c) return function(s) s[a] = s[b] + s[c] end end,
	SUB = function(a, b, c) return function(s) s[a] = s[b] - s[c] end end,
	MUL = function(a, b, c) return function(s) s[a] = s[b] * s[c] end end,
	DIV = function(a, b, c) return function(s) s[a] = s[b] / s[c] end end,
	MOD = function(a, b, c) return function(s) s[a] = s[b] % s[c] end end,
	POW = function(a, b, c) return function(s) s[a] = s[b] ^ s[c] end end,
	IDIV = function(a, b, c) return function(s) s[a] = s[b] // s[c] end end,
	ADDK = function(a, b, _, k) return function(s) s[a] = s[b] + k end end,
	SUBK = function(a, b, _, k) return function(s) s[a] = s[b] - k end end,
	MULK = function(a, b, _, k) return function(s) s[a] = s[b] * k end end,
	DIVK = function(a, b, _, k) return function(s) s[a] = s[b] / k end end,
	MODK = function(a, b, _, k) return function(s) s[a] = s[b] % k end end,
	POWK = function(a, b, _, k) return function(s) s[a] = s[b] ^ k end end,
	IDIVK = function(a, b, _, k) return function(s) s[a] = s[b] // k end end,
	SUBRK = function(a, _, c, k) return function(s) s[a] = k - s[c] end end,
	DIVRK = function(a, _, c, k) return function(s) s[a] = k / s[c] end end,
	AND = function(a, b, c) return function(s) s[a] = s[b] and s[c] end end,
	OR = function(a, b, c) return function(s) s[a] = s[b] or s[c] end end,
	ANDK = function(a, b, _, k) return function(s) s[a] = s[b] and k end end,
	ORK = function(a, b, _, k) return function(s) s[a] = s[b] or k end end,
	NOT = function(a, b) return function(s) s[a] = not s[b] end end,
	MINUS = function(a, b) return function(s) s[a] = -s[b] end end,
	LENGTH = function(a, b) return function(s) s[a] = #s[b] end end,
	CONCAT = function(a, b, c)
		if c == b + 1 then return function(s) s[a] = s[b] .. s[c] end end
		return function(s)
			local v = s[c - 1] .. s[c]
			for i = c - 2, b, -1 do v = s[i] .. v end
			s[a] = v
		end
	end,
	CLOSEUPVALS = function(a)
		return function(s)
			for i, cell in s[OPEN] or {} do
				if i >= a then
					cell[3], cell[1], cell[2], s[OPEN][i] = s[i], cell, 3, nil
				end
			end
		end
	end,
	GETVARARGS = function(a, b)
		local count = b - 2 -- `b` is a register's number here, one more than what stands there
		if count == 1 then return function(s) s[a] = s[MORE][1] end end
		return function(s)
			local more = s[MORE]
			local n = if count < 0 then more.n else count
			for i = 1, n do s[a + i - 1] = more[i] end
			if count < 0 then s[TOP] = a + n - 1 end
		end
	end,
	NEWCLASSMEMBER = function(a, _, c, k) return function(s) s[a][k] = s[c] end end,
}
OPS.GETUDATAKS, OPS.SETUDATAKS, OPS.NAMECALLUDATA = OPS.GETTABLEKS, OPS.SETTABLEKS, OPS.NAMECALL

local function call(a, params, results)
	local p, q, r = a + 1, a + 2, a + 3
	if results == 1 then
		if params == 0 then return function(s) local f = s[a] direct = f s[a] = f() end end
		if params == 1 then return function(s) local f = s[a] direct = f s[a] = f(s[p]) end end
		if params == 2 then return function(s) local f = s[a] direct = f s[a] = f(s[p], s[q]) end end
		if params == 3 then return function(s) local f = s[a] direct = f s[a] = f(s[p], s[q], s[r]) end end
	elseif results == 0 then
		if params == 0 then return function(s) local f = s[a] direct = f f() end end
		if params == 1 then return function(s) local f = s[a] direct = f f(s[p]) end end
		if params == 2 then return function(s) local f = s[a] direct = f f(s[p], s[q]) end end
		if params == 3 then return function(s) local f = s[a] direct = f f(s[p], s[q], s[r]) end end
	end
	return function(s)
		local f, last = s[a], if params < 0 then s[TOP] else a + params
		direct = f
		local got = pack(f(unpack(s, p, last)))
		local n = if results < 0 then got.n else results
		for i = 1, n do s[a + i - 1] = got[i] end
		if results < 0 then s[TOP] = a + n - 1 end
	end
end

-- What a loop over this goes through: a function and its two values.
local function loops(f, state, key)
	if type(f) == "function" then return f, state, key end
	local meta = getmetatable(f)
	if meta == nil and type(f) == "table" then return next, f, nil end
	-- A protected one shows something else: only the real one can be set again
	if type(f) == "table" and type(meta) == "table" and pcall(setmetatable, f, meta) then
		if rawget(meta, "__iter") then return meta.__iter(f) end
		if rawget(meta, "__call") then return f, state, key end
		return next, f, nil
	end
	-- Only Luau itself can go through this one: 8 values at most
	return coroutine.wrap(function()
		for a, b, c, d, e, g, h, i in f, state, key do coroutine.yield(a, b, c, d, e, g, h, i) end
	end)
end

-- So many instructions one after the other, then `last`, which says where it goes on.
local function row(ops, last)
	while #ops > 6 do -- six at a time as one
		local fewer, none = {}, function() end
		for i = 1, #ops, 6 do
			local a, b, c, d, e, f = unpack(ops, i, math.min(i + 5, #ops))
			b, c, d, e, f = b or none, c or none, d or none, e or none, f or none
			table.insert(fewer, function(s, u) a(s, u) b(s, u) c(s, u) d(s, u) e(s, u) f(s, u) end)
		end
		ops = fewer
	end
	local a, b, c, d, e, f = unpack(ops)
	if #ops == 0 then return last end
	if #ops == 1 then return function(s, u) a(s, u) return last(s, u) end end
	if #ops == 2 then return function(s, u) a(s, u) b(s, u) return last(s, u) end end
	if #ops == 3 then return function(s, u) a(s, u) b(s, u) c(s, u) return last(s, u) end end
	if #ops == 4 then return function(s, u) a(s, u) b(s, u) c(s, u) d(s, u) return last(s, u) end end
	if #ops == 5 then return function(s, u) a(s, u) b(s, u) c(s, u) d(s, u) e(s, u) return last(s, u) end end
	return function(s, u) a(s, u) b(s, u) c(s, u) d(s, u) e(s, u) f(s, u) return last(s, u) end
end

-- ---- a function's code to functions

-- Where it can go from here, by its place: [name] = where to, else on. `D` counts from behind the instruction's first word.
local JUMPS = {
	JUMPIF = function(a, _, _, yes, no) return function(s) return if s[a] then yes else no end end,
	JUMPIFNOT = function(a, _, _, yes, no) return function(s) return if s[a] then no else yes end end,
	JUMPIFEQ = function(a, b, _, yes, no) return function(s) return if s[a] == s[b] then yes else no end end,
	JUMPIFLE = function(a, b, _, yes, no) return function(s) return if s[a] <= s[b] then yes else no end end,
	JUMPIFLT = function(a, b, _, yes, no) return function(s) return if s[a] < s[b] then yes else no end end,
	JUMPXEQK = function(a, _, k, yes, no) return function(s) return if s[a] == k then yes else no end end,
	FORNPREP = function(a, _, _, yes, no)
		return function(s)
			for i, what in { "limit", "step", "initial value" } do
				local v = s[a + i - 1]
				s[a + i - 1] = tonumber(v) or error(`invalid 'for' {what} (number expected, got {type(v)})`)
			end
			local limit, step, at = s[a], s[a + 1], s[a + 2]
			return if (if step > 0 then at <= limit else limit <= at) then no else yes
		end
	end,
	FORNLOOP = function(a, _, _, yes, no)
		local by, i = a + 1, a + 2
		return function(s)
			local step = s[by]
			local at = s[i] + step
			s[i] = at
			if step > 0 then return if at <= s[a] then yes else no end
			return if s[a] <= at then yes else no
		end
	end,
	FORGPREP = function(a, _, _, yes)
		return function(s)
			s[a], s[a + 1], s[a + 2] = loops(s[a], s[a + 1], s[a + 2])
			return yes
		end
	end,
	FORGLOOP = function(a, _, k, yes, no)
		local state, key, x, y = a + 1, a + 2, a + 3, a + 4
		if k <= 2 then
			return function(s)
				local v, w = s[a](s[state], s[key])
				s[x], s[y] = v, w
				if v == nil then return no end
				s[key] = v
				return yes
			end
		end
		return function(s)
			local got = pack(s[a](s[state], s[key]))
			for i = 1, k do s[a + 2 + i] = got[i] end
			s[key] = got[1]
			return if got[1] == nil then no else yes
		end
	end,
}
for new, old in { JUMPIFNOTEQ = "JUMPIFEQ", JUMPIFNOTLE = "JUMPIFLE", JUMPIFNOTLT = "JUMPIFLT" } do
	JUMPS[new] = function(a, b, k, yes, no) return JUMPS[old](a, b, k, no, yes) end
end
JUMPS.FORGPREP_INEXT, JUMPS.FORGPREP_NEXT = JUMPS.FORGPREP, JUMPS.FORGPREP

local closure

-- What a function takes along: a value that never changes as it is; else a cell { store, key }, so that both sides see each change.
local function making(p, words, at, a)
	local takes = {}
	for i = 1, p.ups do
		local kind, b = band(shift(words[at + i], 8), 0xFF), band(shift(words[at + i], 16), 0xFF) + 1
		takes[i] = { kind, b }
	end
	return takes, function(s, u)
		local its = create(p.ups)
		s[a] = closure(p, its) -- before the rest: it may take itself along
		for i, t in takes do
			local kind, b = t[1], t[2]
			if kind == 0 then
				its[i] = s[b]
			elseif kind == 2 then
				its[i] = u[b]
			else
				local open = s[OPEN]
				if not open then
					open = {}
					s[OPEN] = open
				end
				local cell = open[b]
				if not cell then
					cell = { s, b }
					open[b] = cell
				end
				its[i] = cell
			end
		end
	end
end

-- `p.cells[i]`: the i-th thing from outside is a cell. Known once the function around it is made.
local function made(p, all, env)
	local words, k, lines, size = p.words, p.k, p.lines, #p.words
	local blocks, number, begins, at = {}, {}, { [1] = true }, 1
	local function parts(i)
		local w = words[i]
		local d = shift(w, 16)
		return NAMES[band(w, 0xFF) + 1], band(shift(w, 8), 0xFF) + 1, band(d, 0xFF) + 1, shift(w, 24), if d < 0x8000 then d else d - 0x10000
	end
	local function goes(i, name, c, d) -- where to, and where on
		local on = i + if sub(name, -1) == "+" then 2 else 1
		if name == "LOADB" then return c > 0 and i + 1 + c, on end
		if name == "JUMPX" then
			local e = shift(words[i], 8)
			return i + 1 + if e < 0x800000 then e else e - 0x1000000, on
		end
		return (sub(name, 1, 4) == "JUMP" or sub(name, 1, 3) == "FOR" or name == "CMPPROTO+") and i + 1 + d, on
	end
	while at <= size do
		local name, _, _, c, d = parts(at)
		local to, on = goes(at, name, c, d)
		if to then begins[to], begins[on] = true, true end
		if name == "RETURN" then begins[on] = true end
		at = if name == "NEWCLOSURE" then on + all[p.its[d + 1]].ups elseif name == "DUPCLOSURE" then on + all[k[d + 1] + 1].ups else on
	end
	for i = 1, size do
		if begins[i] then
			table.insert(blocks, i)
			number[i] = #blocks
		end
	end
	for n, start in blocks do
		local ops, last, i = {}, nil, start
		while not last do
			local full, a, b, c, d = parts(i)
			local to, on = goes(i, full, c, d)
			local name, aux, f = string.gsub(full, "%+", ""), words[i + 1], nil
			local yes, no = to and number[to], number[on]
			local line = lines and lines[i] or 0
			if name == "RETURN" then
				local count = b - 2
				last = if count == 0 then function() return -1 end
					elseif count == 1 then function(s) return 0, s[a] end
					else function(s) return -2, a, if count < 0 then s[TOP] else a + count - 1 end
			elseif name == "LOADB" then
				local v = b == 2
				f = function(s) s[a] = v end
				if to then last = function() return yes end end
			elseif to then
				local key = if name == "JUMPXEQKNIL" then nil
					elseif name == "JUMPXEQKB" then band(aux, 1) == 1
					elseif name == "JUMPXEQKN" or name == "JUMPXEQKS" then k[band(aux, 0xFFFFFF) + 1]
					elseif name == "FORGLOOP" then band(aux, 0xFF) else nil
				if sub(name, 1, 8) == "JUMPXEQK" then
					if aux >= 0x80000000 then yes, no = no, yes end
					last = JUMPS.JUMPXEQK(a, nil, key, yes, no)
				elseif JUMPS[name] then
					last = JUMPS[name](a, (aux or 0) % 256 + 1, key, yes, no)
				else -- JUMP, JUMPBACK, JUMPX, and CMPPROTO, which asks for what we do not have: its other way is always right
					last = function() return yes end
				end
			elseif name == "LOADN" then
				f = OPS.LOADK(a, nil, nil, d)
			elseif name == "GETGLOBAL" or name == "SETGLOBAL" then
				local key = k[aux + 1]
				f = if name == "GETGLOBAL" then function(s) s[a] = env[key] end else function(s) env[key] = s[a] end
			elseif name == "GETIMPORT" then
				local count = shift(aux, 30)
				local x, y, z = k[band(shift(aux, 20), 0x3FF) + 1], k[band(shift(aux, 10), 0x3FF) + 1], k[band(aux, 0x3FF) + 1]
				local root = env[x]
				-- `math.floor` stays what it is; `workspace.CurrentCamera` does not
				if count == 1 and type(root) == "function" then
					f = OPS.LOADK(a, nil, nil, root)
				elseif count == 2 and type(root) == "table" and table.isfrozen(root) and root[y] ~= nil then
					f = OPS.LOADK(a, nil, nil, root[y])
				else
					f = if count == 1 then function(s) s[a] = env[x] end
						elseif count == 2 then function(s) s[a] = env[x][y] end
						else function(s) s[a] = env[x][y][z] end
				end
			elseif name == "GETUPVAL" then
				f = if p.cells[b] then function(s, u) local cell = u[b] s[a] = cell[1][cell[2]] end else function(s, u) s[a] = u[b] end
			elseif name == "SETUPVAL" then
				f = function(s, u) local cell = u[b] cell[1][cell[2]] = s[a] end
			elseif name == "NEWCLOSURE" or name == "DUPCLOSURE" then
				local its = all[if name == "NEWCLOSURE" then p.its[d + 1] else k[d + 1] + 1]
				local takes
				takes, f = making(its, words, i, a)
				for n, t in takes do its.cells[n] = t[1] == 1 or t[1] == 2 and p.cells[t[2]] end
				on += its.ups
			elseif name == "CALL" or name == "CALLFB" then
				f = call(a, b - 2, c - 1)
			elseif name == "NEWTABLE" then
				f = if aux == 0 then function(s) s[a] = {} end else function(s) s[a] = create(aux) end
			elseif name == "DUPTABLE" then
				local shape = k[d + 1]
				f = function(s) s[a] = clone(shape) end
			elseif name == "SETLIST" then
				f = function(s) move(s, b, if c == 0 then s[TOP] else b + c - 2, aux, s[a]) end
			elseif OPS[name] then
				local key = if name == "NAMECALLUDATA" or name == "GETUDATAKS" or name == "SETUDATAKS" then k[band(aux, 0xFFFF) + 1]
					elseif sub(full, -1) == "+" then k[aux + 1]
					elseif name == "SUBRK" or name == "DIVRK" then k[b]
					elseif name == "LOADK" then k[d + 1]
					elseif sub(name, -1) == "K" then k[c + 1] else nil
				f = OPS[name](a, b, c + 1, key)
			elseif name == "LOADKX" then
				f = OPS.LOADK(a, nil, nil, k[aux + 1])
			elseif not string.find("NOP PREPVARARGS COVERAGE FASTCALL FASTCALL1 FASTCALL2 FASTCALL2K FASTCALL3 FASTPCALL", name, 1, true) then
				error(`the bytecode has a {name}, which is not known here`, 0)
			end
			if f then
				where[f] = line
				table.insert(ops, f)
			end
			if last then
				where[last] = line
			elseif begins[on] then
				local next_one = number[on]
				last = function() return next_one end
			end
			i = on
		end
		blocks[n] = row(ops, last)
	end

	-- One function for each closure. Called by the game, it calls itself once more under guard; called by our code, whose guard stands
	-- already further up, it runs at once.
	local params, room, more = p.params, p.room, p.more
	return function(u)
		local me
		me = function(...)
			if direct ~= me then
				direct = me
				return finish(xpcall(me, told, ...))
			end
			direct = nil
			local s = create(room)
			if params > 3 then move(pack(...), 1, params, 1, s) elseif params > 0 then s[1], s[2], s[3] = ... end
			if more then s[MORE] = pack(select(params + 1, ...)) end
			local at, v, w = 1, nil, nil
			repeat at, v, w = blocks[at](s, u) until at <= 0
			if at == 0 then return v end
			if at == -1 then return end
			return unpack(s, v, w)
		end
		return me
	end
end

function closure(p, u)
	p.new = p.new or made(p, p.all, p.env)
	return p.new(u)
end

-- ---- the file format

return function(code, env)
	local at, code = 0, buffer.fromstring(code)
	local function byte()
		at += 1
		return buffer.readu8(code, at - 1)
	end
	local function word()
		at += 4
		return buffer.readu32(code, at - 4)
	end
	local function double()
		at += 8
		return buffer.readf64(code, at - 8)
	end
	local function number() -- 7 bits in each byte
		local n, by = 0, 1
		while true do
			local b = byte()
			n += band(b, 127) * by
			if b < 128 then return n end
			by *= 128
		end
	end
	local version = byte()
	if version < 4 or version > 14 then error(`bytecode of version {version}`, 0) end
	local types = byte()
	local texts = {}
	for i = 1, number() do
		local long = number()
		texts[i] = buffer.readstring(code, at, long)
		at += long
	end
	if types == 3 then
		while byte() ~= 0 do number() end
	end
	local all = {}
	for n = 1, number() do
		local size = version >= 12 and number()
		local start = at
		local p = { room = byte(), params = byte(), ups = byte(), more = byte() ~= 0, words = {}, k = {}, its = {}, cells = {}, all = all, env = env }
		all[n] = p
		byte() -- flags
		at += number() -- types
		for i = 1, number() do p.words[i] = word() end
		local k = p.k
		for i = 1, number() do
			local kind = byte()
			if kind == 1 then k[i] = byte() ~= 0
			elseif kind == 2 then k[i] = double()
			elseif kind == 3 then k[i] = texts[number()]
			elseif kind == 4 then word() -- an import, which also stands in its instruction
			elseif kind == 5 then
				k[i] = {}
				for _ = 1, number() do number() end -- the keys that come later
			elseif kind == 6 then k[i] = number()
			elseif kind == 7 or kind == 11 then
				local read = if kind == 11 then double else function() at += 4 return buffer.readf32(code, at - 4) end
				local x, y, z = read(), read(), read()
				read()
				k[i] = vector.create(x, y, z)
			elseif kind == 8 then
				local shape = {}
				for _ = 1, number() do
					local key, value = number(), word()
					if value < 0x80000000 then shape[k[key + 1]] = k[value + 1] end
				end
				k[i] = shape
			elseif kind ~= 0 then
				error(`the bytecode has a constant of kind {kind}, which is not known here`, 0)
			end
		end
		for i = 1, number() do p.its[i] = number() + 1 end
		number() -- the line it begins on
		number() -- its name
		if byte() ~= 0 then
			local gap, line, lines = byte(), 0, {}
			for i = 1, #p.words do
				line = (line + byte()) % 256
				lines[i] = line
			end
			line = 0
			for i = 0, shift(#p.words - 1, gap) do
				line = (line + word()) % 0x100000000
				for j = bit32.lshift(i, gap) + 1, math.min(bit32.lshift(i + 1, gap), #p.words) do lines[j] += line end
			end
			p.lines = lines
		end
		if size then
			at = start + size
		else
			if byte() ~= 0 then
				for _ = 1, number() do number() number() number() byte() end
				for _ = 1, number() do number() end
			end
			if version >= 11 then
				for _ = 1, number() do byte() number() end
			end
		end
	end
	return closure(all[number() + 1], {})
end
