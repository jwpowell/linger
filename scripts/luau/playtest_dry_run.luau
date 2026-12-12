-- T4 dry run: walk a route through the wash at walking pace, take notes on the way, change the
-- time and add a lamp the way a playtester would ask for them, then end. Build the batch with
-- `lingerctl notes` once the game has closed.
local start = call("camera.get", {}).pos

local function walk_to(dx, dz, yaw_deg)
  local cam = call("camera.get", {}).pos
  local tx, tz = start[1] + dx, start[3] + dz
  local dist = math.sqrt((tx - cam[1]) ^ 2 + (tz - cam[3]) ^ 2)
  local steps = math.max(1, math.floor(dist / 1.4 * 60))
  for i = 1, steps do
    local t = i / steps
    _call("camera.set", {pos = {cam[1] + (tx - cam[1]) * t, cam[2], cam[3] + (tz - cam[3]) * t}, yaw_deg = yaw_deg})
    wait_frames(1)
  end
  wait_seconds(1)
end

local function note(text) local n = call("note.add", {text = text}); print("note", n.id, n.text); wait_seconds(3.5) end

note("Start. Late-afternoon light reads right in brightness, but sky light in the shadows is grainy #shimmer")
walk_to(4, 6, 30)
note("Rocks are small and half buried, they look like pebbles dropped on the sand rather than part of the wash")
walk_to(9, 10, 75)
note("Shadow under the shrub crawls with noise when I stand still, worst in the darkest part")
walk_to(30, 12, 90)
note("The ground ends in a hard edge in the distance, the place feels like a tile #scale")
call("env.time", {hour = 19.4})
wait_seconds(4)
note("Dusk after a jump in time: the screen goes black, the eye is still adapted to daylight and takes minutes to catch up")
call("scene.light", {lumens = 400})
wait_seconds(2)
note("Lamp at waist height: falloff looks plausible, the lit sand is warm, shadows from the lamp are sharp")
walk_to(31, 25, 180)
note("No sound at all. Footsteps and wind would change everything here")
walk_to(6, 8, 210)
note("Back near the shrub at dusk: shadow noise is much worse in low light")
