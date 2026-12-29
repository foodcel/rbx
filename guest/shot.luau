--!nocheck
-- Turns the camera to the things, or finds the piece of the screen that is meant; kit's shot.luau. require(Shot)(list of paths) answers with
-- JSON: { piece, say, held } (or errors when the target cannot be shown); piece = x, y, wide, high as shares of the view. `live` takes the picture then, and
-- `_G.live_back` gives the game its camera and its menus again.
local INPUT = require(script.Parent.Input)
local at_path, named, ME = INPUT.at_path, INPUT.named, game:GetService("Players").LocalPlayer
return function(OF)
if _G.live_back then _G.live_back() end -- the last picture's, should its own trip have got lost
local GRID = 7 -- 7 x 7 rays for each thing and view, 1.3 us each
local camera = workspace.CurrentCamera
local gui = ME and ME:FindFirstChildOfClass("PlayerGui") or game:GetService("StarterGui")
local view = camera.ViewportSize
local out = { say = "" }
local function no(...) error({ string.format(...) }, 0) end
local function say(...) out.say ..= "; " .. string.format(...) end

local function thing(path)
	local got, why = at_path(path)
	if not got then no("%s", why) end
	local layer = got:IsA("LayerCollector") and got or got:FindFirstAncestorWhichIsA("LayerCollector")
	return layer and not layer:IsA("ScreenGui") and layer.Adornee or got -- words that hang on a thing in the world
end

local function draws(o)
	return o.BackgroundTransparency < 1 or (o:IsA("TextLabel") or o:IsA("TextButton") or o:IsA("TextBox")) and o.Text ~= "" or (o:IsA("ImageLabel") or o:IsA("ImageButton")) and o.Image ~= ""
end
local function rect(o, box)
	if o:IsA("GuiObject") then
		if not o.Visible then return end
		if draws(o) then
			local a, b = o.AbsolutePosition, o.AbsolutePosition + o.AbsoluteSize
			box.a, box.b = box.a and box.a:Min(a) or a, box.b and box.b:Max(b) or b
			return
		end
	end
	for _, c in o:GetChildren() do rect(c, box) end
end
local function piece(o, path)
	local up = o
	while up and up ~= game do
		if up:IsA("GuiObject") and not up.Visible then no("%s is not on the screen: %s.Visible is false.", path, named(up)) end
		if up:IsA("LayerCollector") and not up.Enabled then no("%s is not on the screen: %s.Enabled is false.", path, named(up)) end
		up = up.Parent
	end
	local box = {}
	if o:IsA("GuiObject") then box.a, box.b = o.AbsolutePosition, o.AbsolutePosition + o.AbsoluteSize else rect(o, box) end
	if not box.a then no("%s shows nothing on the screen now.", path) end
	local inset = game:GetService("GuiService"):GetGuiInset()
	local a, b = (box.a + inset):Max(Vector2.zero), (box.b + inset):Min(view)
	if b.X - a.X < 1 or b.Y - a.Y < 1 then no("%s is outside the screen: at %s, size %s, the screen is %s.", path, tostring(box.a), tostring(box.b - box.a), tostring(view)) end
	return { a.X / view.X, a.Y / view.Y, (b.X - a.X) / view.X, (b.Y - a.Y) / view.Y }
end

local function parts(o, path)
	if not o:IsA("PVInstance") then o = o:FindFirstAncestorWhichIsA("BasePart") or o end -- a decal, a light, a SurfaceGui: the part that wears it
	if o ~= workspace and not o:IsDescendantOf(workspace) then no("%s is not in the world: nothing outside Workspace is drawn.", path) end
	local shown, all, inside = {}, {}, o:GetDescendants()
	table.insert(inside, o)
	for _, p in inside do
		if p:IsA("BasePart") and not p:IsA("Terrain") then
			table.insert(all, p)
			if p.Transparency < 1 then table.insert(shown, p) end
		end
	end
	if #all == 0 then no("%s has no size: it is a %s without a part in it.", path, o.ClassName) end
	if #shown == 0 then say("%s is invisible (Transparency 1)", path) end
	return o, #shown > 0 and shown or all
end
-- The box around parts, along the axes of `frame`: its middle and its eight corners.
local function around(list, frame)
	local lo, hi, corners = Vector3.one * math.huge, -Vector3.one * math.huge, {}
	for _, p in list do
		local c, s = frame:ToObjectSpace(p.CFrame), p.Size / 2
		local half = (c.RightVector * s.X):Abs() + (c.UpVector * s.Y):Abs() + (c.LookVector * s.Z):Abs()
		lo, hi = lo:Min(c.Position - half), hi:Max(c.Position + half)
	end
	for _, x in { lo.X, hi.X } do for _, y in { lo.Y, hi.Y } do for _, z in { lo.Z, hi.Z } do table.insert(corners, frame * Vector3.new(x, y, z)) end end end
	return frame * ((lo + hi) / 2), corners
end
local TALL = math.tan(math.rad(camera.FieldOfView / 2))
local FLAT = TALL * view.X / view.Y
-- How much of a thing is in view: of the rays from the camera that would meet it, those that nothing stops. nil: rays do not meet it (CanQuery is off).
local function seen(it, eye)
	local x0, x1, y0, y1 = math.huge, -math.huge, math.huge, -math.huge
	for _, p in it.corners do
		local q = eye:PointToObjectSpace(p)
		local z = math.max(-q.Z, 0.1)
		x0, x1, y0, y1 = math.min(x0, q.X / z), math.max(x1, q.X / z), math.min(y0, q.Y / z), math.max(y1, q.Y / z)
	end
	local meets, free = 0, 0
	for i = 1, GRID do for j = 1, GRID do
		local x, y = x0 + (x1 - x0) * (i - 0.5) / GRID, y0 + (y1 - y0) * (j - 0.5) / GRID
		local way = eye:VectorToWorldSpace(Vector3.new(x, y, -1).Unit * 10000)
		local hit = workspace:Raycast(eye.Position, way, it.only)
		if hit then
			meets += 1
			local others, open = RaycastParams.new(), false
			others.IgnoreWater = true
			if it.worn then others:AddToFilter(it.worn) end
			for _ = 1, 6 do -- through glass and invisible walls
				local first = workspace:Raycast(eye.Position, way, others)
				open = not first or first.Distance >= hit.Distance - 0.01
				if open or first.Instance.Transparency < 0.5 then break end
				others:AddToFilter(first.Instance)
			end
			if open and math.abs(x) <= FLAT and math.abs(y) <= TALL then free += 1 end
		end
	end end
	return meets > 0 and free / meets or nil
end
-- A camera that looks at `middle` along `way`, as near as it can be when the points shall fill the share `fill` of the picture.
local function stand(points, middle, way, fill)
	local look = CFrame.lookAt(Vector3.zero, -way)
	local far = 0.5
	for _, p in points do
		local q = look:VectorToObjectSpace(p - middle)
		far = math.max(far, math.abs(q.X) / (FLAT * fill) + q.Z, math.abs(q.Y) / (TALL * fill) + q.Z)
	end
	return look + middle + way * far
end
-- The views to try, best first: raised three quarters, then from high up, then low. `front`: something is to be read there, so straight at it.
local function ways(frame, front)
	local list = front and { front } or {}
	for _, up in { 25, 50, 8 } do
		for _, side in { 35, -35, 145, -145, 90, -90, 0, 180 } do
			local flat = frame:VectorToWorldSpace(CFrame.Angles(0, math.rad(side), 0).LookVector) * Vector3.new(1, 0, 1)
			flat = flat.Magnitude > 0.1 and flat.Unit or Vector3.zAxis
			table.insert(list, flat * math.cos(math.rad(up)) + Vector3.yAxis * math.sin(math.rad(up)))
		end
	end
	return list
end
local asleep = {} -- what rays do not meet, hats and whole maps: awake until this trip ends, and no frame passes meanwhile
local function aim(list)
	local things, all, frame, body = {}, {}, CFrame.identity, nil
	for i, path in list do
		local root, own = parts(thing(path), path)
		local it = { path = path, only = RaycastParams.new() }
		it.only.FilterType, it.only.FilterDescendantsInstances = Enum.RaycastFilterType.Include, own
		if #list == 1 and root:IsA("PVInstance") then frame = root:GetPivot().Rotation end -- a Folder has no front
		it.middle, it.corners = around(own, frame)
		for _, d in root:IsA("BasePart") and root:GetChildren() or {} do -- a sign: seen from its front. Not one that lies on the floor
			local face = (d:IsA("Decal") or d:IsA("SurfaceGui")) and root.CFrame:VectorToWorldSpace(Vector3.fromNormalId(d.Face))
			if face and math.abs(face.Y) < 0.9 then it.front = face end
		end
		body = #list == 1 and root:IsA("BasePart") and root.Parent:FindFirstChildOfClass("Humanoid") -- a head: the face, and from outside the hat
		if body then it.front, it.worn = root.CFrame.LookVector, root.Parent end -- his own hair hides nothing
		table.move(own, 1, #own, #all + 1, all)
		things[i] = it
	end
	for _, p in workspace:GetDescendants() do
		if p:IsA("BasePart") and not p.CanQuery and p.Transparency < 1 then
			p.CanQuery = true
			table.insert(asleep, p)
		end
	end
	local middle, corners = around(all, frame)
	local best = { worth = -math.huge }
	for _, fill in body and { 0.3 } or { 0.67, 1, 1.7 } do -- nearer only where walls leave no room
		for n, way in ways(frame, #list == 1 and things[1].front) do
			-- Even a fully visible view loses its position penalty. A tie keeps the earlier view.
			if best.worth >= 1 - 0.005 * n then break end
			local eye = stand(corners, middle, way, fill)
			local least, shares, worth = 1, {}, -0.005 * n
			for i, it in things do
				local s = seen(it, eye)
				shares[i], least = s or -1, math.min(least, s or 1)
				if it.front and it.front:Dot(eye.Position - it.middle) < 0 then worth -= 0.5 / #things end
			end
			worth += least
			if worth > best.worth then best = { worth = worth, eye = eye, least = least, shares = shares } end
		end
		if best.least > 0.5 then break end
	end
	for i, share in best.shares do
		say(share < 0 and "%s is in the middle (CanQuery is off, so how much of it is free is not known)" or "%s %d %% in view", things[i].path, math.round(share * 100))
	end
	return best.eye, middle
end

-- The place's own camera shows nothing: no ray from it meets anything.
local function blind()
	for x = -0.8, 0.8, 0.2 do for y = -0.8, 0.8, 0.4 do
		if workspace:Raycast(camera.CFrame.Position, camera.CFrame:VectorToWorldSpace(Vector3.new(x * FLAT, y * TALL, -1)) * 5000) then return false end
	end end
	for _, p in workspace:GetDescendants() do if p:IsA("BasePart") and p ~= workspace.Terrain then return true end end
	say("nothing stands in the place yet: does the game build its world at the start? Then put a client part before this")
	return false
end

-- Studio's own picture can aim, too, but a game that moves its camera in every frame wins against it (measured). So we hold the camera, and
-- `BACK`, sent right behind the picture, gives it and the menus back. `Focus` goes along, else the camera of Edit turns by itself. Never touch
-- `CameraType` here: Studio sets it back at the end of each of our trips, also the one that gives it back, and the game's camera stood still.
local function hold(eye, middle)
	local run = game:GetService("RunService")
	if run:IsRunning() and not run:IsClient() then return end -- the server of a game was only asked whether the thing exists; the server alone says yes here
	local was, focus, menus, gun = camera.CFrame, camera.Focus, {}, {}
	for _, p in camera:GetDescendants() do if p:IsA("BasePart") then gun[p] = p.LocalTransparencyModifier; p.LocalTransparencyModifier = 1 end end
	local function set() if not camera.CFrame:FuzzyEq(eye) then camera.CFrame, camera.Focus = eye, CFrame.new(middle) end end
	set()
	local held = { camera:GetPropertyChangedSignal("CFrame"):Connect(set) }
	for _, m in gui:GetChildren() do
		if m:IsA("ScreenGui") then
			menus[m] = false -- what the game wants it to be; some switch theirs on again in every frame
			local function off() if m.Enabled then menus[m], m.Enabled = true, false end end
			off()
			table.insert(held, m:GetPropertyChangedSignal("Enabled"):Connect(off))
		end
	end
	_G.live_back = function()
		_G.live_back = nil
		for _, h in held do h:Disconnect() end
		for m, on in menus do m.Enabled = on end
		for p, old in gun do p.LocalTransparencyModifier = old end
		camera.CFrame, camera.Focus = was, focus
	end
end

local ok, wrong = pcall(function()
	local first = OF[1] and thing(OF[1])
	if first and (first == gui or first:IsA("GuiBase2d") and not first:FindFirstAncestorWhichIsA("BasePart")) then
		if #OF > 1 then no("A picture is a piece of the screen or things in the world: ask for %s in a shot of its own.", OF[1]) end
		out.piece = piece(first, OF[1])
	elseif first then
		hold(aim(OF))
	elseif not ME and blind() then
		say("its own camera shows nothing, so this is the whole place")
		hold(aim({ "Workspace" }))
	end
end)
for _, p in asleep do p.CanQuery = false end
if not ok then
	if _G.live_back then _G.live_back() end
	error(if type(wrong) == "table" then wrong[1] else tostring(wrong), 0)
end
out.held = _G.live_back ~= nil
return game:GetService("HttpService"):JSONEncode(out)
end
