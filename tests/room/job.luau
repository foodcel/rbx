--@ client until game.Players.LocalPlayer.PlayerGui:FindFirstChild("Room") max=60s
--@ click "Count"
--@ server until player:GetAttribute("Count") == 1
--@ click PlayerGui.Room.Say
--@ type hello world
--@ client
local text = game.Players.LocalPlayer.PlayerGui.Room.Say.Text
assert(text == "hello world", text)
workspace:SetAttribute("Look", workspace.CurrentCamera.CFrame.LookVector)
--@ mouse 300 0
--@ client
local turned = math.deg(workspace.CurrentCamera.CFrame.LookVector:Angle(workspace:GetAttribute("Look")))
assert(turned > 5, `the view turned {turned} degrees`)
return turned
--@ press MouseButton1 0.2s
--@ server until player:GetAttribute("Hit") == 1
--@ server
player:SetAttribute("From", player.Character:GetPivot().Position)
--@ key W 1s measure
--@ server
local went = (player.Character:GetPivot().Position - player:GetAttribute("From")).Magnitude
assert(went > 8, `the player went {went} studs`)
return went
--@ tree Workspace.Block
--@ shot room of=Workspace.Block
--@ size 844x390
--@ client
local size = workspace.CurrentCamera.ViewportSize
assert(size == Vector2.new(844, 390), tostring(size))
--@ shot phone
--@ noerrors
