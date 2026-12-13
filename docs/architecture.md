# Architecture

One crate per concern. `pm_engine::Engine` owns the pipeline, and the app, CLI, MCP server and chat
only talk to it.

```mermaid
flowchart LR
  src["model.pmod"] --> lang["pm-lang<br>parse + eval"]
  solve["pm-solve<br>sketch constraints"] --> lang
  lang --> scene["Scene<br>(pm-core)"]
  scene --> brep["pm-brep<br>truck B-rep"]
  scene --> sdf["pm-sdf<br>SDF mesher"]
  brep -- "exact" --> mesh["PartMesh"]
  sdf -- "fallback" --> mesh
  brep --> step["STEP"]
  mesh --> render["pm-render<br>wgpu"] --> png["PNG / viewport"]
  mesh --> draft["pm-draft<br>projection, sections"] --> sheet["pm-sheet<br>layout, dims"] --> pdf["PDF / SVG"]
  engine(["pm-engine<br>Engine + agent tools"])
  engine --- scene
  app["pm-app<br>gpui desktop"] --> engine
  cli["pm-cli<br>pm"] --> engine
  mcp["pm-mcp<br>stdio + HTTP"] --> engine
  ai["pm-ai<br>chat agent"] --> engine
```

The engine caches one mesh per distinct shape, so a slider drag rebuilds only what changed, and it
keeps the last good meshes while the source has errors so the viewport never goes blank.
