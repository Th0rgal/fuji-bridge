import Lake
open System Lake DSL

package «FujiDesktop» where
  moreLeanArgs := #["-DwarningAsError=true"]
  moreLinkArgs := #["-lwayland-client", "-lxkbcommon", "-lfreetype", "-lharfbuzz", "-lfontconfig", "-ldl", "-lm"]

lean_lib «LeanUI» where
  roots := #[`LeanUI]
  precompileModules := false

lean_lib «FujiDesktop» where
  roots := #[`FujiDesktop]

lean_lib «FujiDesktopSpec» where
  roots := #[`FujiDesktop.Spec]

-- C11 leaf shims in `c/` (`-std=gnu11 -O2 -Wall -Wextra -Werror`).
-- Inlined inside `extern_lib` (no top-level `target` blocks) so `turbo-lean` untrusted
-- static Lake config validation accepts it.
extern_lib liblean_ui_c pkg := do
  let cDir := pkg.dir / "c"
  let leanIncludeDir ← getLeanIncludeDir
  let cc := (← IO.getEnv "LEAN_CC").getD "cc"
  let baseInc := #["-I", leanIncludeDir.toString, "-I", cDir.toString]
  let cFlags := #["-std=gnu11", "-O2", "-Wall", "-Wextra", "-Werror", "-fPIC"]
  let wlO ← buildO (pkg.buildDir / "c" / "lean_ui_wayland.o") (← inputTextFile <| cDir / "lean_ui_wayland.c") baseInc cFlags cc
  -- FreeType and HarfBuzz keep their headers in a subdirectory; LEANUI_TEXT_CFLAGS overrides
  -- the system locations (Nix store paths, a private sysroot).
  let textFlags : Array String :=
    match (← IO.getEnv "LEANUI_TEXT_CFLAGS") with
    | some f => ((f.splitOn " ").filter (· ≠ "")).toArray
    | none => #["-I/usr/include/freetype2", "-I/usr/include/harfbuzz"]
  let txO ← buildO (pkg.buildDir / "c" / "lean_ui_text.o") (← inputTextFile <| cDir / "lean_ui_text.c") (baseInc ++ textFlags) cFlags cc
  -- The CPU rasterizer helpers must round exactly like the shader: no fused multiply-add.
  let vkO ← buildO (pkg.buildDir / "c" / "lean_ui_vulkan.o") (← inputTextFile <| cDir / "lean_ui_vulkan.c") baseInc #["-std=gnu11", "-O2", "-Wall", "-Wextra", "-Werror", "-ffp-contract=off", "-fPIC"] cc
  let vkBridgeO ← buildO (pkg.buildDir / "c" / "lean_ui_vk_bridge.o") (← inputTextFile <| cDir / "lean_ui_vk_bridge.c") baseInc cFlags cc
  buildStaticLib (pkg.staticLibDir / nameToStaticLib "lean_ui_c") #[wlO, txO, vkO, vkBridgeO]

@[default_target]
lean_exe «fuji-bridge-desktop» where
  root := `FujiDesktop.Main
  supportInterpreter := false
