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

target lean_ui_wayland_o pkg : FilePath := do
  let oFile := pkg.buildDir / "c" / "lean_ui_wayland.o"
  let srcJob ← inputTextFile <| pkg.dir / "c" / "lean_ui_wayland.c"
  let leanIncludeDir ← getLeanIncludeDir
  let cDir := pkg.dir / "c"
  buildO oFile srcJob #["-I", leanIncludeDir.toString, "-I", cDir.toString] #["-std=gnu11", "-O2", "-Wall", "-Wextra", "-Werror", "-fPIC"] ((← IO.getEnv "LEAN_CC").getD "cc")

target lean_ui_text_o pkg : FilePath := do
  let oFile := pkg.buildDir / "c" / "lean_ui_text.o"
  let srcJob ← inputTextFile <| pkg.dir / "c" / "lean_ui_text.c"
  let leanIncludeDir ← getLeanIncludeDir
  let cDir := pkg.dir / "c"
  let textFlags : Array String :=
    match (← IO.getEnv "LEANUI_TEXT_CFLAGS") with
    | some f => ((f.splitOn " ").filter (· ≠ "")).toArray
    | none => #["-I/usr/include/freetype2", "-I/usr/include/harfbuzz"]
  buildO oFile srcJob (#["-I", leanIncludeDir.toString, "-I", cDir.toString] ++ textFlags) #["-std=gnu11", "-O2", "-Wall", "-Wextra", "-Werror", "-fPIC"] ((← IO.getEnv "LEAN_CC").getD "cc")

target lean_ui_vulkan_o pkg : FilePath := do
  let oFile := pkg.buildDir / "c" / "lean_ui_vulkan.o"
  let srcJob ← inputTextFile <| pkg.dir / "c" / "lean_ui_vulkan.c"
  let leanIncludeDir ← getLeanIncludeDir
  let cDir := pkg.dir / "c"
  buildO oFile srcJob #["-I", leanIncludeDir.toString, "-I", cDir.toString] #["-std=gnu11", "-O2", "-Wall", "-Wextra", "-Werror", "-ffp-contract=off", "-fPIC"] ((← IO.getEnv "LEAN_CC").getD "cc")

target lean_ui_vk_bridge_o pkg : FilePath := do
  let oFile := pkg.buildDir / "c" / "lean_ui_vk_bridge.o"
  let srcJob ← inputTextFile <| pkg.dir / "c" / "lean_ui_vk_bridge.c"
  let leanIncludeDir ← getLeanIncludeDir
  let cDir := pkg.dir / "c"
  buildO oFile srcJob #["-I", leanIncludeDir.toString, "-I", cDir.toString] #["-std=gnu11", "-O2", "-Wall", "-Wextra", "-Werror", "-fPIC"] ((← IO.getEnv "LEAN_CC").getD "cc")

extern_lib liblean_ui_c pkg := do
  let wlO ← lean_ui_wayland_o.fetch
  let txO ← lean_ui_text_o.fetch
  let vkO ← lean_ui_vulkan_o.fetch
  let vkBridgeO ← lean_ui_vk_bridge_o.fetch
  buildStaticLib (pkg.staticLibDir / nameToStaticLib "lean_ui_c") #[wlO, txO, vkO, vkBridgeO]

@[default_target]
lean_exe «fuji-bridge-desktop» where
  root := `FujiDesktop.Main
  supportInterpreter := false
