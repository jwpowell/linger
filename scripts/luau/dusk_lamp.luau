-- Example experiment: step through dusk and log the eye and a light probe every second of planet time.
call("env.time", {hour = 19.0})
local id = light({lumens = 600, kelvin = 2400}).overlay_seq
for i = 1, 5 do
  wait_seconds(1)
  local s = state()
  local p = probe_light({points = {{s.camera.pos[1], s.camera.pos[2] - 1.6, s.camera.pos[3] - 1.5}}})
  print(string.format("tick %d  hour %.3f  sun %.1f deg  ground %.2f lux  eye %.1f cd/m2",
    s.tick, s.hour, s.sun_elevation_deg, p.readings[1].total_lux, s.eye.adapted_cd_m2))
end
set("render.view_mode", 3)
wait_frames(2)
local f = capture({scale = 0.25})
set("render.view_mode", 0)
return {overlay_seq = id, false_colour_frame = f.path}
