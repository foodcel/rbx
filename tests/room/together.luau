--@ server until #game.Players:GetPlayers() >= 2 max=60s
local names = {}
for _, one in game.Players:GetPlayers() do table.insert(names, one.Name) end
table.sort(names)
return `{player.Name} sees {table.concat(names, ", ")} in {game.JobId}`
--@ client until #game.Players:GetPlayers() >= 2 and game.Players:GetPlayers()[2].Character max=30s
--@ key W 1s measure
--@ shot together
--@ wait 5s
--@ noerrors
