import Lake
open Lake DSL

package «FujiDesktop» where
  moreLeanArgs := #["-DwarningAsError=true"]

lean_lib «FujiDesktop» where
  roots := #[`FujiDesktop]

lean_lib «FujiDesktopSpec» where
  roots := #[`FujiDesktop.Spec]

@[default_target]
lean_exe «fuji-bridge-desktop» where
  root := `FujiDesktop.Main
