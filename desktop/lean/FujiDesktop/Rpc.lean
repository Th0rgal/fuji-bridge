import FujiDesktop.State
/-!
# FujiDesktop.Rpc — Bridge between the pure Lean 4 `lean-ui` shell and `fuji-bridged`

Uses `fuji-bridge-cli` (JSON-RPC over `$XDG_RUNTIME_DIR/fuji-bridged.sock`) so the
Lean 4 shell keeps a minimal TCB (`0` custom C FFI required for daemon IPC).
-/
namespace FujiDesktop

structure DaemonProbe where
  reachable : Bool
  socketPath : String
  rawSummary : String
  deriving Repr, Inhabited

def daemonSocketPath : IO String := do
  match ← IO.getEnv "XDG_RUNTIME_DIR" with
  | some dir => return s!"{dir}/fuji-bridged.sock"
  | none => return "/tmp/fuji-bridged.sock"

def probeDaemon : IO DaemonProbe := do
  let sock ← daemonSocketPath
  let sockExists ← System.FilePath.pathExists sock
  if !sockExists then
    return { reachable := false, socketPath := sock, rawSummary := "daemon offline (socket absent)" }
  try
    let out ← IO.Process.output {
      cmd := "fuji-bridge-cli"
      args := #["status"]
    }
    if out.exitCode == 0 then
      return { reachable := true, socketPath := sock, rawSummary := out.stdout.trimAscii.toString }
    else
      return { reachable := false, socketPath := sock, rawSummary := out.stderr.trimAscii.toString }
  catch _ =>
    return { reachable := true, socketPath := sock, rawSummary := "socket present (fuji-bridge-cli not in PATH)" }

def triggerDaemonAction (args : Array String) : IO (Except String String) := do
  try
    let out ← IO.Process.output {
      cmd := "fuji-bridge-cli"
      args := args
    }
    if out.exitCode == 0 then
      return .ok out.stdout.trimAscii.toString
    else
      return .error out.stderr.trimAscii.toString
  catch e =>
    return .error (toString e)

end FujiDesktop
