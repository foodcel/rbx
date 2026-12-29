-- What the player did, counted on the server: the job reads it there
game.ReplicatedStorage.Did.OnServerEvent:Connect(function(plr, what)
	if what == "Count" or what == "Hit" then
		plr:SetAttribute(what, (plr:GetAttribute(what) or 0) + 1)
	end
end)
