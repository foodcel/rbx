local did = game.ReplicatedStorage:WaitForChild("Did")

script.Parent:WaitForChild("Count").Activated:Connect(function()
	did:FireServer("Count")
end)
game.UserInputService.InputBegan:Connect(function(input, taken)
	if input.UserInputType == Enum.UserInputType.MouseButton1 and not taken then
		did:FireServer("Hit")
	end
end)
