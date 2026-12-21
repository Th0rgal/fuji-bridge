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
  autoSync : Bool := true
  importFormat : String := "jpg-raw"
  b2Syncing : Bool := false
  b2Done : Nat := 0
  b2Total : Nat := 0
  b2SpeedMbpsX10 : Nat := 0
  b2LastError : String := ""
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
      autoSync := (lookupKv kvs "auto_sync") != "0"
      importFormat := let f := lookupKv kvs "import_format"; if f.isEmpty then "jpg-raw" else f
      b2Syncing := lookupKv kvs "b2_syncing" == "1"
      b2Done := (lookupKv kvs "b2_done").toNat?.getD 0
      b2Total := (lookupKv kvs "b2_total").toNat?.getD 0
      b2SpeedMbpsX10 := (lookupKv kvs "b2_speed_mbps_x10").toNat?.getD 0
      b2LastError := lookupKv kvs "b2_last_error"
    }

structure LibraryData where
  photosDir : String := ""
  totalFiles : Nat := 0
  archivedCount : Nat := 0
  offloadedRafs : Nat := 0
  offloadableRafBytes : Nat := 0
  tiles : List PhotoTile := []
  deriving Repr, Inhabited

private def parseTileRow (idx : Nat) (cols : List String) : Option PhotoTile :=
  -- Row format: TILE \t id \t stem \t w \t h \t hasJpg \t hasRaw \t archB2 \t film \t sizeBytes \t captured \t filePath \t rawPath \t thumbPath \t thumbW \t thumbH \t handle [\t rawOffloaded \t rawB2Name]
  match cols with
  | "TILE" :: idS :: stem :: wS :: hS :: jpgS :: rawS :: b2S :: film :: szS :: cap :: fPath :: rPath :: tPath :: twS :: thS :: hdlS :: rest =>
    let (rawOff, rawB2) := match rest with
      | offS :: b2Name :: _ => (offS == "1", b2Name)
      | offS :: [] => (offS == "1", "")
      | [] => (false, "")
    some {
      id := idS.toNat?.getD (idx + 1)
      stem := stem
      widthPx := max 1 (wS.toNat?.getD 6000)
      heightPx := max 1 (hS.toNat?.getD 4000)
      hasJpeg := jpgS == "1"
      hasRaw := rawS == "1"
      archivedB2 := b2S == "1"
      rawOffloaded := rawOff
      rawB2Name := rawB2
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
    let mut offloadedRafs := 0
    let mut offloadableRafBytes := 0
    let mut tiles : Array PhotoTile := #[]
    for line in lines do
      let cols := line.splitOn "\t"
      match cols with
      | "META" :: "photos_dir" :: v :: _ => photosDir := v
      | "META" :: "total_files" :: v :: _ => totalFiles := v.toNat?.getD 0
      | "META" :: "archived_b2" :: v :: _ => archivedCount := v.toNat?.getD 0
      | "META" :: "offloaded_rafs" :: v :: _ => offloadedRafs := v.toNat?.getD 0
      | "META" :: "offloadable_raf_bytes" :: v :: _ => offloadableRafBytes := v.toNat?.getD 0
      | _ =>
        if let some t := parseTileRow tiles.size cols then
          tiles := tiles.push t
    return .ok { photosDir, totalFiles, archivedCount, offloadedRafs, offloadableRafBytes, tiles := tiles.toList }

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

structure CardPreviewsPayload where
  previewRunning : Bool := false
  busy : Bool := false
  done : Nat := 0
  total : Nat := 0
  phase : String := "Idle"
  tiles : List PhotoTile := []
  deriving Repr, Inhabited

def startBrowse (transport : String := "auto") (latest : Option Nat := none) : IO (Except String Unit) := do
  let mut args := #["ui", "browse-start", "--transport", transport]
  if let some n := latest then
    if n > 0 then
      args := args ++ #["--latest", toString n]
  match ← runCli args with
  | .error e => return .error e
  | .ok _ => return .ok ()

def fetchCardPreviews : IO (Except String CardPreviewsPayload) := do
  match ← runCli #["ui", "card-previews"] with
  | .error e => return .error e
  | .ok raw =>
    let mut previewRunning := false
    let mut busy := false
    let mut done := 0
    let mut total := 0
    let mut phase := "Idle"
    let mut tiles : Array PhotoTile := #[]
    for line in raw.splitOn "\n" do
      let cols := line.splitOn "\t"
      match cols with
      | "META" :: "preview_running" :: v :: _ => previewRunning := v == "1"
      | "META" :: "busy" :: v :: _ => busy := v == "1"
      | "META" :: "done" :: v :: _ => done := v.toNat?.getD 0
      | "META" :: "total" :: v :: _ => total := v.toNat?.getD 0
      | "META" :: "phase" :: v :: _ => phase := v
      | _ =>
        if let some t := parseTileRow tiles.size cols then
          tiles := tiles.push t
    return .ok { previewRunning, busy, done, total, phase, tiles := tiles.toList }

def fetchBrowse (transport : String := "auto") (latest : Option Nat := none) : IO (Except String (String × List PhotoTile)) := do
  let mut args := #["ui", "browse", "--transport", transport]
  if let some n := latest then
    if n > 0 then
      args := args ++ #["--latest", toString n]
  match ← runCli args with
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

def triggerImport (transport : String := "auto") (format : ImportFormat := .jpgAndRaw)
    (latest : Option Nat := none) (onlyHandles : List Nat := []) : IO (Except String String) := do
  let fmtArg := match format with
    | .jpgOnly => "jpg"
    | .jpgAndRaw => "jpg-raw"
    | .rawOnly => "raw"
  let mut args := #["ui", "import", "--transport", transport, "--format", fmtArg]
  if let some n := latest then
    if n > 0 then
      args := args ++ #["--latest", toString n]
  if !onlyHandles.isEmpty then
    let csv := String.intercalate "," (onlyHandles.map toString)
    args := args ++ #["--only", csv]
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

-- ============================================================================
-- Folio Photos Auto-Sync Bridge (local folio-photosd / folio-photos-cli + hub)
-- ============================================================================

def folioHubUrl : IO String := do
  match ← IO.getEnv "FOLIO_HUB_URL" with
  | some u =>
    let clean := u.trimAscii.toString
    if !clean.isEmpty then
      return if clean.endsWith "/" then (clean.dropEnd 1).toString else clean
  | none => pure ()
  return "http://10.88.50.30:8742"

def folioSocketPath : IO String := do
  match ← IO.getEnv "FOLIO_SOCKET" with
  | some p =>
    let clean := p.trimAscii.toString
    if !clean.isEmpty then return clean
  | none => pure ()
  match ← IO.getEnv "XDG_RUNTIME_DIR" with
  | some dir => return s!"{dir}/folio-photosd.sock"
  | none => return "/tmp/folio-photosd.sock"

private def runCmd (cmd : String) (args : Array String) : IO (Except String String) := do
  try
    let out ← IO.Process.output { cmd := cmd, args := args }
    if out.exitCode == 0 then
      return .ok out.stdout
    else
      let err := out.stderr.trimAscii.toString
      let msg := if err.isEmpty then out.stdout.trimAscii.toString else err
      return .error msg
  catch e =>
    return .error (toString e)

private def escapeJsonStr (s : String) : String :=
  s.foldl (fun acc c =>
    if c == '\\' then acc ++ "\\\\"
    else if c == '"' then acc ++ "\\\""
    else if c == '\n' then acc ++ "\\n"
    else acc.push c) ""

private def urlEncodeFilename (s : String) : String :=
  s.foldl (fun acc c =>
    if c.isAlphanum || c == '-' || c == '_' || c == '.' then acc.push c
    else if c == ' ' then acc ++ "%20"
    else acc.push c) ""

private def computeFileSha256 (path : String) : IO (Except String String) := do
  match ← runCmd "sha256sum" #[path] with
  | .error e => return .error s!"sha256sum failed: {e}"
  | .ok out =>
    let trimmed := out.trimAscii.toString
    match trimmed.splitOn " " with
    | sha :: _ =>
      if sha.length == 64 then return .ok sha
      else return .error s!"unexpected sha256 output: {trimmed}"
    | [] => return .error "empty sha256sum output"

private def currentEpochMs : IO Nat := do
  match ← runCmd "date" #["+%s%3N"] with
  | .ok out =>
    if let some ms := out.trimAscii.toString.toNat? then
      return ms
  | .error _ => pure ()
  match ← runCmd "date" #["+%s"] with
  | .ok out =>
    if let some secs := out.trimAscii.toString.toNat? then
      return secs * 1000
  | .error _ => pure ()
  return 1700000000000

private def extractStemFromFilename (fname : String) : String :=
  let fp : System.FilePath := fname
  match fp.fileStem with
  | some st => st.toUpper
  | none => fname.toUpper

/-- Extract uppercase stems from `"filename":"..."` occurrences in a Folio JSON response. -/
def parseFolioJsonStems (raw : String) : List String :=
  let parts := raw.splitOn "\"filename\""
  match parts with
  | [] | [_] => []
  | _ :: rest =>
    rest.filterMap fun chunk =>
      let afterColon := match chunk.splitOn ":" with
        | _ :: tail => ":".intercalate tail
        | [] => ""
      match afterColon.splitOn "\"" with
      | _ :: fname :: _ =>
        let st := extractStemFromFilename fname
        if st.isEmpty then none else some st
      | _ => none

/-- Pull currently favorited Fuji stems from local `folio-photosd` or the Folio hub. -/
def fetchFolioLikedStems : IO (List String) := do
  let sock ← folioSocketPath
  if ← System.FilePath.pathExists sock then
    match ← runCmd "folio-photos-cli" #["library", "{\"source\":\"fuji\",\"favorites_only\":true,\"limit\":2000}"] with
    | .ok raw =>
      let stems := parseFolioJsonStems raw
      if !stems.isEmpty then return stems
    | .error _ => pure ()
  let hub ← folioHubUrl
  match ← runCmd "curl" #["-fsS", "--max-time", "3", s!"{hub}/v1/assets?source=fuji&favorites_only=true&limit=2000"] with
  | .ok raw => return parseFolioJsonStems raw
  | .error _ => return []

/-- Sync a FujiDesktop like/star into Folio Photos via local `folio-photosd` / `folio-photos-cli`,
    falling back to direct HTTP `POST /v1/upload` + `POST /v1/ops` against the Folio hub. -/
def syncFolioLike (tile : PhotoTile) (liked : Bool) : IO (Except String String) := do
  let filePath := if !tile.filePath.isEmpty then tile.filePath else tile.rawPath
  if filePath.isEmpty then
    return .error s!"no local file path for {tile.stem}"
  let sha ← match ← computeFileSha256 filePath with
    | .ok h => pure h
    | .error e => return .error e

  let fp : System.FilePath := filePath
  let parentDir := (fp.parent.map (·.toString)).getD ""
  let fileName := fp.fileName.getD s!"{tile.stem}.JPG"
  let valStr := if liked then "true" else "false"

  -- 1. Prefer local `folio-photosd` via `folio-photos-cli` when daemon socket is up
  let sock ← folioSocketPath
  if ← System.FilePath.pathExists sock then
    if liked && !parentDir.isEmpty then
      let impParams := "{\"path\":\"" ++ escapeJsonStr parentDir ++ "\",\"source\":\"fuji\"}"
      let _ ← runCmd "folio-photos-cli" #["import_dir", impParams]
    let favParams := "{\"sha\":\"" ++ sha ++ "\",\"value\":" ++ valStr ++ "}"
    match ← runCmd "folio-photos-cli" #["toggle_favorite", favParams] with
    | .ok out =>
      let okFlag := (out.splitOn "\"ok\":false").length <= 1
      if okFlag then
        let _ ← runCmd "folio-photos-cli" #["sync_now", "{}"]
        return .ok s!"{if liked then "★ Starred" else "Unstarred"} {tile.stem} in Folio Photos"
    | .error _ => pure ()

  -- 2. Fallback: if local daemon isn't running, try direct `folio-photosd import-dir` best-effort
  --    and push directly to the Folio hub (`POST /v1/upload` + `POST /v1/ops`) via `curl`.
  let hub ← folioHubUrl
  if liked then
    let encName := urlEncodeFilename fileName
    let uploadUrl := s!"{hub}/v1/upload?source=fuji&filename={encName}"
    match ← runCmd "curl" #["-fsS", "--max-time", "25", "-X", "POST", "-H", "Content-Type: application/octet-stream", "--data-binary", s!"@{filePath}", uploadUrl] with
    | .ok _ => pure ()
    | .error e => return .error s!"Folio upload failed: {e}"

  let wallMs ← currentEpochMs
  let opsJson :=
    "{\"ops\":[{\"hlc\":{\"wall_ms\":" ++ toString wallMs ++
    ",\"counter\":0,\"device_id\":\"desktop-fuji-bridge\"},\"asset\":\"" ++ sha ++
    "\",\"op\":\"set_favorite\",\"value\":" ++ valStr ++ "}]}"
  match ← runCmd "curl" #["-fsS", "--max-time", "10", "-X", "POST", "-H", "Content-Type: application/json", "--data-raw", opsJson, s!"{hub}/v1/ops"] with
  | .ok _ =>
    return .ok s!"{if liked then "★ Starred" else "Unstarred"} {tile.stem} -> synced to Folio hub"
  | .error e =>
    return .error s!"Folio hub sync failed: {e}"

private def parentDirOf (path : String) : String :=
  let fp : System.FilePath := path
  match fp.parent with
  | some p => let s := p.toString; if s.isEmpty then "." else s
  | none => "."

/-- Open a photo's containing folder in the system file explorer, highlighting the exact file via
    FreeDesktop `org.freedesktop.FileManager1.ShowItems` when available and falling back to `xdg-open`. -/
def openInFolder (tile : PhotoTile) (photosDir : String) : IO (Except String String) := do
  let localFile? : Option String ← do
    if !tile.filePath.isEmpty && (← System.FilePath.pathExists tile.filePath) then
      pure (some tile.filePath)
    else if !tile.rawPath.isEmpty && (← System.FilePath.pathExists tile.rawPath) then
      pure (some tile.rawPath)
    else
      pure none
  match localFile? with
  | some targetPath =>
    let fileUri := s!"file://{targetPath}"
    let dbusOk ←
      try
        let res ← IO.Process.output {
          cmd := "dbus-send"
          args := #[
            "--session", "--dest=org.freedesktop.FileManager1", "--type=method_call",
            "/org/freedesktop/FileManager1", "org.freedesktop.FileManager1.ShowItems",
            s!"array:string:{fileUri}", "string:"
          ]
        }
        pure (res.exitCode == 0)
      catch _ =>
        pure false
    if dbusOk then
      return .ok s!"Opened {tile.stem} in file explorer"
    let dir := parentDirOf targetPath
    try
      let _ ← IO.Process.spawn { cmd := "xdg-open", args := #[dir] }
      return .ok s!"Opened folder {dir}"
    catch e =>
      return .error s!"Failed to open folder {dir}: {e}"
  | none =>
    let fallbackDir ←
      if !photosDir.isEmpty && (← System.FilePath.pathExists photosDir) then
        pure photosDir
      else
        let home := (← IO.getEnv "HOME").getD ""
        let d1 := s!"{home}/Pictures/fuji"
        if !home.isEmpty && (← System.FilePath.pathExists d1) then pure d1
        else pure home
    if fallbackDir.isEmpty then
      return .error s!"{tile.stem} is on the camera card (import it first)"
    try
      let _ ← IO.Process.spawn { cmd := "xdg-open", args := #[fallbackDir] }
      return .ok s!"Opened library folder {fallbackDir}"
    catch e =>
      return .error s!"Failed to open folder {fallbackDir}: {e}"

/-- Hand off `photosDir` to local `folio-photosd` (`import_dir --source fuji` + `sync_now`)
    so freshly imported Fuji photos appear in Folio Photos Desktop & Android within seconds. -/
def syncFolioLibrary (photosDir : String) : IO (Except String String) := do
  let dir ←
    if !photosDir.isEmpty then pure photosDir
    else
      let home := (← IO.getEnv "HOME").getD ""
      pure s!"{home}/Pictures/fuji"
  let sock ← folioSocketPath
  if !(← System.FilePath.pathExists sock) then
    return .error "folio-photosd not running"
  let impParams := "{\"path\":\"" ++ escapeJsonStr dir ++ "\",\"source\":\"fuji\"}"
  match ← runCmd "folio-photos-cli" #["import_dir", impParams] with
  | .error e => return .error s!"Folio import_dir failed: {e}"
  | .ok _ =>
    let _ ← runCmd "folio-photos-cli" #["sync_now", "{}"]
    return .ok "Synced library to Folio Photos"

/-- Open Folio Photos Desktop in full library mode (focusing an already-running Folio window
    via single-instance deep-link when available) filtered to Fujifilm or straight to the shot's Lightbox. -/
def openInFolio (tile? : Option PhotoTile) : IO (Except String String) := do
  let args : Array String :=
    match tile? with
    | some t =>
      if !t.stem.isEmpty then #["--fuji", "--open-stem", t.stem]
      else #["--fuji"]
    | none => #["--fuji"]
  try
    let _ ← IO.Process.spawn { cmd := "folio-photos-desktop", args := args }
    let label := tile?.map (·.stem) |>.getD "Fujifilm library"
    return .ok s!"Opened {label} in Folio Photos"
  catch e =>
    return .error s!"Could not launch folio-photos-desktop: {e}"

/-- Persist `auto_sync` and/or `import_format` settings in `fuji-bridged`'s SQLite database. -/
def persistDaemonSettings (autoSync : Option Bool) (fmt : Option ImportFormat) : IO Unit := do
  let mut args : Array String := #["ui", "set-settings"]
  if let some a := autoSync then
    args := args ++ #["--auto-sync", if a then "true" else "false"]
  if let some f := fmt then
    args := args ++ #["--import-format", f.toCliArg]
  let _ ← runCli args
  pure ()

/-- Safely offload local `.RAF` files that are SHA-256 verified in Backblaze B2. -/
def offloadVerifiedRafs (dryRun : Bool) (stems : List String := []) : IO (Except String String) := do
  let mut args : Array String := #["offload-rafs"]
  if dryRun then args := args.push "--dry-run"
  if !stems.isEmpty then
    args := args ++ #["--only", ",".intercalate stems]
  runCli args

/-- Re-fetch an offloaded `.RAF` file from Backblaze B2 back into `~/Pictures/fuji`. -/
def fetchRafFromB2 (filename : String) : IO (Except String String) := do
  runCli #["fetch-raf", filename]

end FujiDesktop
