-- PG2 dry run in the windowed game, by the keys a playtester presses: the stream (8 then G off),
-- the spade (7, F), the hands (E to lift a stone, E to set it down), walking (footprints), and the
-- storm front (9, then ] to move the clock through it). Returns what each step did and the frame
-- times over the whole run.
local f0 = call("ping", {}).frame
local out = {}
local function key(k, shift) call("hud.key", {key = k, shift = shift or false}) end
local function walk(seconds)
  call("player.input", {keys = {"forward"}})
  wait_seconds(seconds)
  call("player.input", {keys = {}})
end

-- The stream.
key("Digit8")
wait_seconds(8)
out.stream = call("scene.list", {}).weather
key("KeyG")
wait_seconds(1)

-- The spade: one bite and a throw.
key("Digit7")
wait_seconds(3)
key("KeyF")
local g = call("ground.state", {})
while g.busy do wait_frames(10); g = call("ground.state", {}) end
out.dig_cm = (g.generated_m - g.surface_m) * 100
key("KeyF")
wait_seconds(2)

-- Hands: find the nearest stone light enough to lift, face it, E, step, E.
local cam = call("camera.get", {})
local near = call("scene.list", {near = 6.0}).objects or {}
local target
for _, o in ipairs(near) do
  if o.kind == "rock" and (o.scale or 1) < 0.25 then target = o; break end
end
if target then
  local dx, dz = target.pos[1] - cam.pos[1], target.pos[3] - cam.pos[3]
  local d = math.sqrt(dx * dx + dz * dz)
  local p = {target.pos[1] - dx / d * 1.2, cam.pos[2], target.pos[3] - dz / d * 1.2}
  local dy = target.pos[2] - (p[2])
  _call("camera.set", {pos = p, yaw_deg = math.deg(math.atan2(dx, -dz)), pitch_deg = math.deg(math.atan2(dy, 1.2))})
  wait_seconds(1)
  key("KeyE")
  wait_seconds(1)
  out.held = call("stones.state", {})
  walk(1.5)
  key("KeyE")
  wait_seconds(3)
  out.set_down = call("stones.state", {})
else
  out.held = "no small stone within 6 m"
end

-- Walking: footprints behind.
walk(4)

-- The storm front: scenario 9, then the clock on to the gust and the rain.
key("Digit9")
wait_seconds(4)
out.front_far = call("state", {}).weather
-- Shift+] steps 5 minutes: 9 km at 12 m/s is 12.5 minutes to the line, the rain core just after.
for _ = 1, 3 do key("BracketRight", true); wait_seconds(2) end
wait_seconds(3)
out.front_later = call("state", {}).weather
key("KeyC")
wait_seconds(2)
out.front_cleared = call("state", {}).weather
out.timings = call("timings", {since_frame = f0})
return out
