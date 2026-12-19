# Reference elevation data

Real terrain for M1's line "slope and drainage statistics of a generated region sit within the range of real
elevation data for the same kind of terrain".

- Source: AWS Terrain Tiles (terrarium encoding), https://registry.opendata.aws/terrain-tiles/, zoom 12. Over
  these regions the tiles are built from SRTM 1 arc-second (NASA/USGS, public domain); the tile set's attribution
  list is at https://github.com/tilezen/joerd/blob/master/docs/attribution.md.
- `scripts/dem_fetch.py` downloads ten regions (4x4 tiles, 1024 px, about 30 km at 26 to 35 m per pixel) into
  `.dem-cache/` (gitignored). `target/fast/relief dem` measures them with `planet::relief` and writes
  `dem-stats.json`, which the generator's tests read. The heights themselves are not committed.

| Kind | Regions |
| --- | --- |
| young_range | Annapurna south face, Southern Alps (Alpine Fault), Taiwan Central Range, Bernese Oberland |
| basin_range | Sierra Nevada east front, Toiyabe Range, Panamint Range and Death Valley |
| old_range | Great Smoky Mountains, Allegheny Mountains |
| plains | Smoky Hills, Kansas |
