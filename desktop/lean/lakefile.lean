import Lake
open System Lake DSL

package «FujiDesktop» where
  moreLeanArgs := #["-DwarningAsError=true"]
  moreLinkArgs := #["-lwayland-client", "-lxkbcommon", "-lfreetype", "-lharfbuzz", "-lfontconfig", "-ldl", "-lm"]

require «lean-ui» from ".lake/packages/lean-ui/lean"

lean_lib «FujiDesktop» where
  roots := #[`FujiDesktop]

lean_lib «FujiDesktopSpec» where
  roots := #[`FujiDesktop.Spec]

@[default_target]
lean_exe «fuji-bridge-desktop» where
  root := `FujiDesktop.Main
  supportInterpreter := false
