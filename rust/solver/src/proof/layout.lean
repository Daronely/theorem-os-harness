import Lake
import Lake.Load.Workspace

open Lake Lean System

-- Ask the pinned Lake to elaborate the Git-bound configs with the workspace's dependency
-- options. This namespace contains only the configuration inputs and an empty build cache.
unsafe def main : IO Unit := do
  let root := FilePath.mk "/workspace"
  let (elan?, some lean, some lake) ← findInstall?
    | throw <| IO.userError "missing pinned Lake installation"
  let .ok lakeEnv ← (Env.compute lake lean elan? true).toBaseIO
    | throw <| IO.userError "failed to initialize Lake"
  let cfg : LoadConfig := {
    lakeEnv, wsDir := root, reconfigure := true, updateToolchain := false
    packageOverrides := ← Manifest.loadEntries (root / "overrides.json")
  }
  let some ws ← (loadWorkspace cfg).toBaseIO
    | throw <| IO.userError "failed to load the locked workspace"
  let mut result := #[]
  for pkg in ws.packages do
    if pkg.wsIdx == 0 then continue
    for lib in pkg.leanLibs do
      let sourceOnly := lib.config.needs.isEmpty && lib.extraDepTargets.isEmpty &&
        pkg.extraDepTargets.isEmpty && !lib.precompileImports && !lib.config.precompileLibrary &&
        lib.plugins.isEmpty && lib.dynlibs.isEmpty && lib.leanArgs.isEmpty && lib.weakLeanArgs.isEmpty
      result := result.push <| Json.mkObj [
        ("dir", toJson pkg.dir.toString), ("srcDir", toJson (pkg.config.srcDir / lib.config.srcDir).toString),
        ("roots", toJson (lib.roots.map toString)), ("globs", toJson (lib.config.globs.map toString)),
        ("sourceOnly", toJson sourceOnly), ("options", toJson lib.leanOptions), ("id", toJson pkg.id?)]
  IO.println (Json.arr result).compress
