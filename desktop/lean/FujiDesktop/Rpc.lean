import FujiDesktop.State
/-!
# FujiDesktop.Rpc — Bridge between pure Lean 4 `FujiDesktop` and `fuji-bridged`

Speaks to `fuji-bridged` via `fuji-bridge-cli ui <cmd>` (over `$XDG_RUNTIME_DIR/fuji-bridged.sock`),
parsing compact TSV records with `0` `import Lean` overhead and `0` custom C FFI.
-/
namespace FujiDesktop

structure DaemonProbe where
  reachable : Bool
  socketPath : String
  rawSummary : String
  deriving Repr, Inhabited

def daemonSocketPath : IO String := do
  match ← IO.getEnv "FUJI_BRIDGE_SOCKET" with
  | some p => if !p.isEmpty then return p
  | none => pure ()
  match ← IO.getEnv "XDG_RUNTIME_DIR" with
  | some dir => return s!"{dir}/fuji-bridged.sock"
  | none => return "/tmp/fuji-bridged.sock"

def resolveCliBin : IO String := do
  match ← IO.getEnv "FUJI_BRIDGE_CLI" with
  | some p => if !p.isEmpty then return p
  | none => pure ()
  return "fuji-bridge-cli"

private def runCli (args : Array String) : IO (Except String String) := do
  let bin ← resolveCliBin
  try
    let out ← IO.Process.output { cmd := bin, args := args }
    if out.exitCode == 0 then
      return .ok out.stdout
    else
      let err := out.stderr.trimAscii.toString
      let msg := if err.isEmpty then out.stdout.trimAscii.toString else err
      return .error msg
  catch e =>
    return .error (toString e)

def probeDaemon : IO DaemonProbe := do
  let sock ← daemonSocketPath
  let sockExists ← System.FilePath.pathExists sock
  if !sockExists then
    return { reachable := false, socketPath := sock, rawSummary := "daemon offline (socket absent)" }
  match ← runCli #["ui", "status"] with
  | .ok out =>
    return { reachable := true, socketPath := sock, rawSummary := out.trimAscii.toString }
  | .error err =>
    return { reachable := false, socketPath := sock, rawSummary := err }

structure StatusData where
  online : Bool := false
  busy : Bool := false
  phase : String := "Idle"
  connected : Bool := false
  batteryPct : Option Nat := none
  usbName : String := ""
  bleName : String := ""
  bleAddr : String := ""
  photosDir : String := ""
  b2Remote : String := ""
  speedMbpsX10 : Nat := 0
  doneCount : Nat := 0
  totalCount : Nat := 0
  deriving Repr, Inhabited

private def parseKvLines (raw : String) : List (String × String) :=
  (raw.splitOn "\n").filterMap fun line =>
    let parts := line.splitOn "\t"
    match parts with
    | k :: v :: _ => some (k.trimAscii.toString, v.trimAscii.toString)
    | _ => none

private def lookupKv (kvs : List (String × String)) (key : String) : String :=
  (kvs.find? (fun p => p.1 == key)).map (·.2) |>.getD ""

def fetchStatus : IO (Except String StatusData) := do
  match ← runCli #["ui", "status"] with
  | .error e => return .error e
  | .ok raw =>
    let kvs := parseKvLines raw
    let battStr := lookupKv kvs "battery"
    let batt := battStr.toNat?
    return .ok {
      online := true
      busy := lookupKv kvs "busy" == "1"
      phase := let p := lookupKv kvs "phase"; if p.isEmpty then "Idle" else p
      connected := lookupKv kvs "connected" == "1"
      batteryPct := batt
      usbName := lookupKv kvs "usb_name"
      bleName := lookupKv kvs "ble_name"
      bleAddr := lookupKv kvs "ble_addr"
      photosDir := lookupKv kvs "photos_dir"
      b2Remote := lookupKv kvs "b2_remote"
      speedMbpsX10 := (lookupKv kvs "speed_mbps_x10").toNat?.getD 0
      doneCount := (lookupKv kvs "done_count").toNat?.getD 0
      totalCount := (lookupKv kvs "total_count").toNat?.getD 0
    }

structure LibraryData where
  photosDir : String := ""
  totalFiles : Nat := 0
  archivedCount : Nat := 0
  tiles : List PhotoTile := []
  deriving Repr, Inhabited

private def parseTileRow (idx : Nat) (cols : List String) : Option PhotoTile :=
  -- Row format: TILE \t id \t stem \t w \t h \t hasJpg \t hasRaw \t archB2 \t film \t sizeBytes \t captured \t filePath \t rawPath \t thumbPath \t thumbW \t thumbH \t handle
  match cols with
  | "TILE" :: idS :: stem :: wS :: hS :: jpgS :: rawS :: b2S :: film :: szS :: cap :: fPath :: rPath :: tPath :: twS :: thS :: hdlS :: _ =>
    some {
      id := idS.toNat?.getD (idx + 1)
      stem := stem
      widthPx := max 1 (wS.toNat?.getD 6000)
      heightPx := max 1 (hS.toNat?.getD 4000)
      hasJpeg := jpgS == "1"
      hasRaw := rawS == "1"
      archivedB2 := b2S == "1"
      recipeFilm := film
      sizeBytes := szS.toNat?.getD 0
      captured := cap
      filePath := fPath
      rawPath := rPath
      thumbPath := tPath
      thumbW := twS.toNat?.getD 0
      thumbH := thS.toNat?.getD 0
      handle := hdlS.toNat?.getD 0
    }
  | _ => none

def fetchLibrary (limit : Nat := 60) : IO (Except String LibraryData) := do
  match ← runCli #["ui", "library", "--limit", toString limit] with
  | .error e => return .error e
  | .ok raw =>
    let lines := raw.splitOn "\n"
    let mut photosDir := ""
    let mut totalFiles := 0
    let mut archivedCount := 0
    let mut tiles : Array PhotoTile := #[]
    for line in lines do
      let cols := line.splitOn "\t"
      match cols with
      | "META" :: "photos_dir" :: v :: _ => photosDir := v
      | "META" :: "total_files" :: v :: _ => totalFiles := v.toNat?.getD 0
      | "META" :: "archived_b2" :: v :: _ => archivedCount := v.toNat?.getD 0
      | _ =>
        if let some t := parseTileRow tiles.size cols then
          tiles := tiles.push t
    return .ok { photosDir, totalFiles, archivedCount, tiles := tiles.toList }

def fetchRecipes : IO (Except String (List RecipeGroup)) := do
  match ← runCli #["ui", "recipes"] with
  | .error e => return .error e
  | .ok raw =>
    let mut out : Array RecipeGroup := #[]
    for line in raw.splitOn "\n" do
      let cols := line.splitOn "\t"
      match cols with
      | "RECIPE" :: film :: countS :: sample :: sig :: tPath :: twS :: thS :: _ =>
        out := out.push {
          film := film
          count := countS.toNat?.getD 1
          sampleStem := sample
          signature := sig
          thumbPath := tPath
          thumbW := twS.toNat?.getD 0
          thumbH := thS.toNat?.getD 0
        }
      | _ => pure ()
    return .ok out.toList

def fetchBrowse (transport : String := "auto") (latest : Nat := 36) : IO (Except String (String × List PhotoTile)) := do
  match ← runCli #["ui", "browse", "--transport", transport, "--latest", toString latest] with
  | .error e => return .error e
  | .ok raw =>
    let mut summary := "Card scanned"
    let mut tiles : Array PhotoTile := #[]
    for line in raw.splitOn "\n" do
      let cols := line.splitOn "\t"
      match cols with
      | "SUMMARY" :: s :: _ => summary := s
      | _ =>
        if let some t := parseTileRow tiles.size cols then
          tiles := tiles.push t
    return .ok (summary, tiles.toList)

def triggerImport (transport : String := "auto") (format : ImportFormat := .jpgAndRaw) (latest : Option Nat := some 25) : IO (Except String String) := do
  let fmtArg := match format with
    | .jpgOnly => "jpg"
    | .jpgAndRaw => "jpg-raw"
    | .rawOnly => "raw"
  let mut args := #["ui", "import", "--transport", transport, "--format", fmtArg]
  if let some n := latest then
    args := args ++ #["--latest", toString n]
  runCli args

structure ViewerDetails where
  rgbaPath : String := ""
  width : Nat := 0
  height : Nat := 0
  recipeRows : List (String × String) := []
  exifRows : List (String × String) := []
  deriving Repr, Inhabited

def fetchPhotoDetails (filePath : String) (maxEdge : Nat := 1400) : IO (Except String ViewerDetails) := do
  if filePath.isEmpty then return .error "no local file"
  match ← runCli #["ui", "inspect", "--path", filePath, "--max-edge", toString maxEdge] with
  | .error e => return .error e
  | .ok raw =>
    let mut rgbaPath := ""
    let mut w := 0
    let mut h := 0
    let mut rRows : Array (String × String) := #[]
    let mut eRows : Array (String × String) := #[]
    for line in raw.splitOn "\n" do
      let cols := line.splitOn "\t"
      match cols with
      | "IMAGE" :: p :: ws :: hs :: _ =>
        rgbaPath := p
        w := ws.toNat?.getD 0
        h := hs.toNat?.getD 0
      | "RECIPE_ROW" :: k :: v :: _ => rRows := rRows.push (k, v)
      | "EXIF_ROW" :: k :: v :: _ => eRows := eRows.push (k, v)
      | _ => pure ()
    return .ok { rgbaPath, width := w, height := h, recipeRows := rRows.toList, exifRows := eRows.toList }

def fetchDiagnostics : IO (Except String (List String)) := do
  match ← runCli #["ui", "diagnostics"] with
  | .error e => return .error e
  | .ok raw =>
    let lines := (raw.splitOn "\n").filter (fun l => !l.trimAscii.toString.isEmpty)
    return .ok lines

def fetchBackups : IO (Except String (List BackupEntry)) := do
  match ← runCli #["ui", "backups"] with
  | .error e => return .error e
  | .ok raw =>
    let mut out : Array BackupEntry := #[]
    for line in raw.splitOn "\n" do
      let cols := line.splitOn "\t"
      match cols with
      | "BACKUP" :: name :: szS :: path :: _ =>
        out := out.push { name, sizeBytes := szS.toNat?.getD 0, path }
      | _ => pure ()
    return .ok out.toList

def triggerDaemonAction (args : Array String) : IO (Except String String) :=
  runCli args

end FujiDesktop
