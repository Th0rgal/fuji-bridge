import LeanUI.Defs
import LeanUI.Kernel
import LeanUI.Text
import LeanUI.Vulkan
import LeanUI.Runtime
import FujiDesktop.Theme
import FujiDesktop.State
import FujiDesktop.GridLayout
import FujiDesktop.Rpc
import FujiDesktop.Ui
/-!
# FujiDesktop.Main — Pure Lean 4 `lean-ui` live Wayland + Vulkan desktop application

Supports:
- Interactive live Wayland window (`--dark` / `--light`, `--no-gpu`, `--width`, `--height`):
  connects to `fuji-bridged` via `$XDG_RUNTIME_DIR/fuji-bridged.sock`, displays real decoded
  Fujifilm thumbnails & full-res viewer photos, scans USB-C / BLE / Wi-Fi cameras, extracts
  MakerNote recipes, and triggers B2 archives.
- `--self-test`: validates Orb Dark & Quiet Ink Light palettes, justified photo-grid invariants,
  format/filter state transitions, and daemon connectivity.
- `--headless-golden <out.png>`: renders a deterministic RGBA8 PNG preview via `LeanUI.Vulkan`.
-/
namespace FujiDesktop

open LeanUI

private def demoTiles : List PhotoTile :=
  [ { id := 101, stem := "DSCF4418", widthPx := 6000, heightPx := 4000, hasJpeg := true, hasRaw := true, archivedB2 := true, recipeFilm := "Classic Chrome" }
  , { id := 102, stem := "DSCF4419", widthPx := 4000, heightPx := 6000, hasJpeg := true, hasRaw := false, archivedB2 := true, recipeFilm := "Nostalgic Neg." }
  , { id := 103, stem := "DSCF4420", widthPx := 6000, heightPx := 4000, hasJpeg := true, hasRaw := true, archivedB2 := false, recipeFilm := "Acros + Ye" }
  , { id := 104, stem := "DSCF4421", widthPx := 6000, heightPx := 3375, hasJpeg := false, hasRaw := true, archivedB2 := false, recipeFilm := "Reala Ace" }
  ]

def initialDemoState (mode : ThemeMode) : FujiState :=
  { theme := mode
    page := .photos
    tab := .imported
    format := .jpgAndRaw
    filter := .all
    camera :=
      { cameraName := "X100VI"
        link := .usb
        batteryPct := some 80
        busy := false
        phase := "Connected · USB"
        speedMbpsX10 := 251
        doneCount := 4
        totalCount := 4 }
    importedTiles := demoTiles }

def initialLiveState (mode : ThemeMode) : FujiState :=
  { theme := mode
    page := .photos
    tab := .imported
    format := .jpgAndRaw
    filter := .all
    statusMessage := "Loading library & probing camera..." }

/-- Pending background command emitted by UI interactions. -/
inductive BgCommand where
  | refreshAll
  | scanCamera (transport : String)
  | importCamera (transport : String) (format : ImportFormat) (latest : Option Nat) (onlyHandles : List Nat := [])
  | inspectPhoto (tileId : Nat) (path : String)
  | runBackup
  | runArchiveB2 (dryRun : Bool)
  | runCompare
  | runSpeedTest
  | stopTransfer
  | toggleFolioLike (tile : PhotoTile) (liked : Bool)
  deriving Repr

/-- Incoming async updates delivered from background worker tasks. -/
inductive BgUpdate where
  | status (s : StatusData)
  | library (l : LibraryData)
  | recipes (rs : List RecipeGroup)
  | backups (bs : List BackupEntry)
  | diagnostics (lines : List String)
  | browseProgress (running : Bool) (done : Nat) (total : Nat) (phase : String) (tiles : List PhotoTile)
  | browseDone (summary : String) (tiles : List PhotoTile)
  | viewerLoaded (tileId : Nat) (details : ViewerDetails)
  | folioLikedStems (stems : List String)
  | message (msg : String)
  | busyFlag (busy : Bool) (phase : String)

private structure ImageCache where
  pathToId : List (String × Nat) := []
  buffers : Array Text.ImageBuffer := #[]
  gen : Nat := 0

private def loadRgbaIntoCache (cacheRef : IO.Ref ImageCache) (path : String) (w h : Nat) : IO (Option Nat) := do
  if path.isEmpty || w == 0 || h == 0 then return none
  let c ← cacheRef.get
  if let some (_, id) := c.pathToId.find? (fun p => p.1 == path) then
    return some id
  try
    let bytes ← IO.FS.readBinFile path
    if bytes.size < w * h * 4 then return none
    let id := c.buffers.size
    let nextBufs := c.buffers.push { width := w, height := h, rgba := bytes }
    cacheRef.set { pathToId := (path, id) :: c.pathToId, buffers := nextBufs, gen := c.gen + 1 }
    return some id
  catch _ =>
    return none

private def attachThumbsToTiles (cacheRef : IO.Ref ImageCache) (tiles : List PhotoTile) : IO (List PhotoTile) := do
  let mut out : Array PhotoTile := #[]
  for t in tiles do
    let tid ← loadRgbaIntoCache cacheRef t.thumbPath t.thumbW t.thumbH
    out := out.push { t with texId := tid }
  return out.toList

private def attachThumbsToRecipes (cacheRef : IO.Ref ImageCache) (rs : List RecipeGroup) : IO (List RecipeGroup) := do
  let mut out : Array RecipeGroup := #[]
  for r in rs do
    let tid ← loadRgbaIntoCache cacheRef r.thumbPath r.thumbW r.thumbH
    out := out.push { r with texId := tid }
  return out.toList

private def pushUpdate (qRef : IO.Ref (Array BgUpdate)) (notify : IO Unit) (u : BgUpdate) : IO Unit := do
  qRef.modify (·.push u)
  notify

private def spawnCommand (cmd : BgCommand) (qRef : IO.Ref (Array BgUpdate))
    (cacheRef : IO.Ref ImageCache) (notify : IO Unit) : IO Unit := do
  let _ ← IO.asTask (prio := .dedicated) do
    match cmd with
    | .refreshAll =>
      if let .ok st ← fetchStatus then
        pushUpdate qRef notify (.status st)
      if let .ok lib ← fetchLibrary 5000 then
        let tilesWithImg ← attachThumbsToTiles cacheRef lib.tiles
        pushUpdate qRef notify (.library { lib with tiles := tilesWithImg })
      if let .ok rs ← fetchRecipes then
        let rsWithImg ← attachThumbsToRecipes cacheRef rs
        pushUpdate qRef notify (.recipes rsWithImg)
      if let .ok bs ← fetchBackups then
        pushUpdate qRef notify (.backups bs)
      if let .ok ds ← fetchDiagnostics then
        pushUpdate qRef notify (.diagnostics ds)
      let favStems ← fetchFolioLikedStems
      if !favStems.isEmpty then
        pushUpdate qRef notify (.folioLikedStems favStems)
    | .scanCamera tr =>
      pushUpdate qRef notify (.browseProgress true 0 0 s!"Scanning camera ({tr})..." [])
      match ← startBrowse tr none with
      | .error err =>
        pushUpdate qRef notify (.busyFlag false "Idle")
        pushUpdate qRef notify (.message s!"Scan error: {err}")
      | .ok () =>
        -- Stream live previews continuously so the user can select & preempt-import while scanning
        let mut keepPolling := true
        let mut idleTicks := 0
        while keepPolling do
          IO.sleep 350
          match ← fetchCardPreviews with
          | .ok snap =>
            let withImg ← attachThumbsToTiles cacheRef snap.tiles
            pushUpdate qRef notify (.browseProgress snap.previewRunning snap.done snap.total snap.phase withImg)
            if !snap.previewRunning then
              idleTicks := idleTicks + 1
              if idleTicks >= 2 then
                keepPolling := false
                let summary := s!"Loaded {withImg.length} camera shots"
                pushUpdate qRef notify (.browseDone summary withImg)
            else
              idleTicks := 0
          | .error _ =>
            idleTicks := idleTicks + 1
            if idleTicks >= 4 then
              keepPolling := false
      if let .ok st ← fetchStatus then
        pushUpdate qRef notify (.status st)
    | .importCamera tr fmt latest onlyHandles =>
      let label :=
        if !onlyHandles.isEmpty then s!"Direct import ({onlyHandles.length} selected)..."
        else s!"Importing ({tr})..."
      pushUpdate qRef notify (.busyFlag true label)
      match ← triggerImport tr fmt latest onlyHandles with
      | .ok msg =>
        pushUpdate qRef notify (.busyFlag false "Done")
        pushUpdate qRef notify (.message msg.trimAscii.toString)
        if let .ok lib ← fetchLibrary 5000 then
          let withImg ← attachThumbsToTiles cacheRef lib.tiles
          pushUpdate qRef notify (.library { lib with tiles := withImg })
        if let .ok rs ← fetchRecipes then
          let rsWithImg ← attachThumbsToRecipes cacheRef rs
          pushUpdate qRef notify (.recipes rsWithImg)
      | .error err =>
        pushUpdate qRef notify (.busyFlag false "Stopped")
        pushUpdate qRef notify (.message s!"Import error: {err}")
      if let .ok st ← fetchStatus then
        pushUpdate qRef notify (.status st)
    | .inspectPhoto tileId path =>
      if let .ok det ← fetchPhotoDetails path 1400 then
        let _ ← loadRgbaIntoCache cacheRef det.rgbaPath det.width det.height
        pushUpdate qRef notify (.viewerLoaded tileId det)
    | .runBackup =>
      pushUpdate qRef notify (.busyFlag true "Backing up camera settings over BLE...")
      match ← triggerDaemonAction #["backup"] with
      | .ok msg =>
        pushUpdate qRef notify (.busyFlag false "Backup saved")
        pushUpdate qRef notify (.message msg.trimAscii.toString)
        if let .ok bs ← fetchBackups then
          pushUpdate qRef notify (.backups bs)
      | .error err =>
        pushUpdate qRef notify (.busyFlag false "Idle")
        pushUpdate qRef notify (.message s!"Backup error: {err}")
    | .runArchiveB2 dry =>
      pushUpdate qRef notify (.busyFlag true (if dry then "Checking B2 archive (dry-run)..." else "Archiving to B2..."))
      let args := if dry then #["archive-b2", "--dry-run"] else #["archive-b2"]
      match ← triggerDaemonAction args with
      | .ok msg =>
        pushUpdate qRef notify (.busyFlag false "Idle")
        pushUpdate qRef notify (.message msg.trimAscii.toString)
      | .error err =>
        pushUpdate qRef notify (.busyFlag false "Idle")
        pushUpdate qRef notify (.message s!"B2: {err}")
    | .runCompare =>
      pushUpdate qRef notify (.busyFlag true "Running VirtualBody fault compare...")
      match ← triggerDaemonAction #["compare"] with
      | .ok msg =>
        pushUpdate qRef notify (.busyFlag false "Idle")
        let lines := (msg.splitOn "\n").filter (fun l => !l.trimAscii.toString.isEmpty)
        pushUpdate qRef notify (.diagnostics ("--- VirtualBody XApp vs Bridge Compare ---" :: lines))
        pushUpdate qRef notify (.message "VirtualBody compare finished")
      | .error err =>
        pushUpdate qRef notify (.busyFlag false "Idle")
        pushUpdate qRef notify (.message s!"Compare error: {err}")
    | .runSpeedTest =>
      pushUpdate qRef notify (.busyFlag true "Running USB PTP speed benchmark...")
      match ← triggerDaemonAction #["speed-test", "--transport", "usb"] with
      | .ok msg =>
        pushUpdate qRef notify (.busyFlag false "Idle")
        let lines := (msg.splitOn "\n").filter (fun l => !l.trimAscii.toString.isEmpty)
        pushUpdate qRef notify (.diagnostics ("--- USB Speed Test ---" :: lines))
        pushUpdate qRef notify (.message "Speed test finished")
      | .error err =>
        pushUpdate qRef notify (.busyFlag false "Idle")
        pushUpdate qRef notify (.message s!"Speed test error: {err}")
    | .stopTransfer =>
      let _ ← triggerDaemonAction #["ui", "stop"]
      pushUpdate qRef notify (.busyFlag false "Stopped")
      pushUpdate qRef notify (.message "Stop requested")
    | .toggleFolioLike tile liked =>
      match ← syncFolioLike tile liked with
      | .ok msg => pushUpdate qRef notify (.message msg)
      | .error err => pushUpdate qRef notify (.message s!"Folio sync: {err}")

private def applyUpdate (cache : ImageCache) (st : FujiState) (u : BgUpdate) : FujiState :=
  match u with
  | .status s =>
    let lk : LinkKind :=
      if !s.usbName.isEmpty then .usb
      else if s.connected then .wifi
      else if !s.bleName.isEmpty then .ble
      else .none
    { st with
      daemonOnline := s.online
      photosDir := if s.photosDir.isEmpty then st.photosDir else s.photosDir
      b2Remote := s.b2Remote
      usbCameraName := s.usbName
      bleCameraName := s.bleName
      bleCameraAddr := s.bleAddr
      camera :=
        { st.camera with
          cameraName := if !s.usbName.isEmpty then s.usbName else if !s.bleName.isEmpty then s.bleName else "No camera"
          link := lk
          batteryPct := s.batteryPct
          busy := s.busy
          phase := s.phase
          speedMbpsX10 := s.speedMbpsX10
          doneCount := s.doneCount
          totalCount := s.totalCount } }
  | .library l =>
    let tilesWithLikes := l.tiles.map fun t =>
      { t with liked := t.liked || st.likedStems.contains t.stem.toUpper }
    { st with
      photosDir := if l.photosDir.isEmpty then st.photosDir else l.photosDir
      totalFiles := l.totalFiles
      archivedCount := l.archivedCount
      importedTiles := tilesWithLikes
      statusMessage := s!"Loaded {l.tiles.length} shots from library" }
  | .recipes rs => { st with recipes := rs }
  | .backups bs => { st with backups := bs }
  | .diagnostics lines => { st with diagLines := lines }
  | .browseProgress running done total ph tiles =>
    let tilesWithLikes := tiles.map fun t =>
      { t with liked := t.liked || st.likedStems.contains t.stem.toUpper }
    { st with
      tab := .camera
      page := .photos
      previewRunning := running
      cameraTiles := if tilesWithLikes.isEmpty && !st.cameraTiles.isEmpty then st.cameraTiles else tilesWithLikes
      camera :=
        { st.camera with
          busy := running || st.camera.busy
          phase := ph
          doneCount := done
          totalCount := total }
      statusMessage := if running then s!"Streaming previews ({tilesWithLikes.length}) · click/Shift/Cmd to select" else st.statusMessage }
  | .browseDone summary tiles =>
    let tilesWithLikes := tiles.map fun t =>
      { t with liked := t.liked || st.likedStems.contains t.stem.toUpper }
    { st with
      tab := .camera
      page := .photos
      previewRunning := false
      cameraTiles := tilesWithLikes
      camera := { st.camera with busy := false, phase := "Card ready", doneCount := tiles.length, totalCount := tiles.length }
      statusMessage := summary }
  | .viewerLoaded tileId det =>
    if st.viewerTileId == some tileId then
      let tid := (cache.pathToId.find? (fun p => p.1 == det.rgbaPath)).map (·.2)
      { st with
        viewerTexId := tid.orElse (fun _ => st.viewerTexId)
        viewerRecipeRows := det.recipeRows
        viewerExifRows := det.exifRows }
    else st
  | .folioLikedStems stems =>
    let merged := stems.foldl (fun acc s => let k := s.toUpper; if acc.contains k then acc else k :: acc) st.likedStems
    let upd (ts : List PhotoTile) := ts.map fun t => { t with liked := t.liked || merged.contains t.stem.toUpper }
    { st with
      likedStems := merged
      importedTiles := upd st.importedTiles
      cameraTiles := upd st.cameraTiles }
  | .message m => { st with statusMessage := m }
  | .busyFlag busy ph =>
    { st with camera := { st.camera with busy := busy, phase := ph }, statusMessage := ph }

private structure LiveModel where
  ui : FujiState
  pendingCmds : List BgCommand := []
  deriving Inhabited

private def handleEvent (rt : Runtime.RuntimeState LiveModel) (m : LiveModel) (ev : Event) : LiveModel × Damage :=
  let vp := rt.viewportDeviceRect
  let st := m.ui
  let withCmd (nextUi : FujiState) (c : BgCommand) : LiveModel × Damage :=
    ({ ui := nextUi, pendingCmds := m.pendingCmds ++ [c] }, some vp)
  let onlyUi (nextUi : FujiState) (d : Damage := some vp) : LiveModel × Damage :=
    ({ m with ui := nextUi }, d)
  let openTile (s : FujiState) (tileId : Nat) : LiveModel × Damage :=
    let s1 := reduce s (.openViewer tileId)
    let s2 := { s1 with viewerRecipeRows := [], viewerExifRows := [] }
    match (activeTiles s2).find? (fun t => t.id == tileId) with
    | some t =>
      if !t.filePath.isEmpty then withCmd s2 (.inspectPhoto tileId t.filePath)
      else onlyUi s2
    | none => onlyUi s2
  let toggleViewerLike (s : FujiState) : LiveModel × Damage :=
    match s.viewerTileId.bind (fun vid => (activeTiles s).find? (fun t => t.id == vid)) with
    | some t =>
      let s1 := reduce s (.toggleLike t.stem)
      let nextLiked := s1.likedStems.contains t.stem.toUpper
      let msg := s!"{if nextLiked then "Starring" else "Unstarring"} {t.stem} in Folio Photos..."
      withCmd { s1 with statusMessage := msg } (.toggleFolioLike t nextLiked)
    | none => (m, none)

  match ev with
  | .activate eid =>
    if eid == Ui.idTabCamera then
      onlyUi (reduce st (.switchTab .camera))
    else if eid == Ui.idTabImported then
      onlyUi (reduce st (.switchTab .imported))
    else if eid == Ui.idFilterAll then
      onlyUi (reduce st (.setFilter .all))
    else if eid == Ui.idFilterRaw then
      onlyUi (reduce st (.setFilter .rawOnly))
    else if eid == Ui.idFilterUnarch then
      onlyUi (reduce st (.setFilter .unarchivedB2))
    else if eid == Ui.idFmtJpg then
      onlyUi (reduce st (.setFormat .jpgOnly))
    else if eid == Ui.idFmtJpgRaw then
      onlyUi (reduce st (.setFormat .jpgAndRaw))
    else if eid == Ui.idFmtRaw then
      onlyUi (reduce st (.setFormat .rawOnly))
    else if eid == Ui.idBtnTheme then
      onlyUi (reduce st .toggleTheme)
    else if eid == Ui.idBtnZoomIn then
      onlyUi (reduce st (.zoomBy 30))
    else if eid == Ui.idBtnZoomOut then
      onlyUi (reduce st (.zoomBy (-30)))
    else if eid == Ui.idBtnPalette then
      onlyUi (reduce st .openPalette)
    else if eid == Ui.idPaletteBackdrop then
      onlyUi (reduce st .escape)
    else if eid == Ui.idNavPhotos then
      onlyUi (reduce st (.switchPage .photos))
    else if eid == Ui.idNavRecipes then
      onlyUi (reduce st (.switchPage .recipes))
    else if eid == Ui.idNavBackup then
      onlyUi (reduce st (.switchPage .backup))
    else if eid == Ui.idNavDiagnostics then
      onlyUi (reduce st (.switchPage .diagnostics))
    else if eid == Ui.idBtnScanUsb then
      withCmd { st with statusMessage := "Scanning camera over USB..." } (.scanCamera "usb")
    else if eid == Ui.idBtnBleWifi then
      withCmd { st with statusMessage := "Waking camera over BLE -> Wi-Fi..." } (.scanCamera "ble-wifi")
    else if eid == Ui.idBtnImport then
      let selHandles : List Nat :=
        if st.tab == .camera && !st.selectedIds.isEmpty then
          (st.cameraTiles.filter (fun t => st.selectedIds.contains t.id && t.handle > 0)).map (·.handle)
        else []
      let msg :=
        if !selHandles.isEmpty then s!"Direct import ({selHandles.length} selected)..."
        else "Starting full import..."
      withCmd { st with statusMessage := msg, previewRunning := false, selectedIds := [] }
        (.importCamera "auto" st.format none selHandles)
    else if eid == Ui.idBtnStop then
      if st.tab == .camera && !st.selectedIds.isEmpty && !st.previewRunning then
        onlyUi (reduce st .clearSelection)
      else
        withCmd { st with previewRunning := false } .stopTransfer
    else if eid == Ui.idBtnArchiveB2 then
      withCmd st (.runArchiveB2 true)
    else if eid == Ui.idBtnRefresh then
      withCmd { st with statusMessage := "Refreshing..." } .refreshAll
    else if eid == Ui.idBtnBackupRun then
      withCmd st .runBackup
    else if eid == Ui.idBtnCompareRun then
      withCmd st .runCompare
    else if eid == Ui.idBtnSpeedTest then
      withCmd st .runSpeedTest
    else if eid == Ui.idViewerClose then
      onlyUi (reduce st .escape)
    else if eid == Ui.idViewerInspector then
      onlyUi (reduce st .toggleInspector)
    else if eid == Ui.idViewerLike then
      toggleViewerLike st
    else if eid == Ui.idViewerPrev then
      let s1 := reduce st (.stepViewer (-1))
      match s1.viewerTileId with
      | some id => openTile s1 id
      | none => onlyUi s1
    else if eid == Ui.idViewerNext then
      let s1 := reduce st (.stepViewer 1)
      match s1.viewerTileId with
      | some id => openTile s1 id
      | none => onlyUi s1
    else if eid >= Ui.idTileBase then
      let tileId := eid - Ui.idTileBase
      let shiftHeld := (st.modsHeld &&& 0x01) != 0
      let cmdOrCtrlHeld := (st.modsHeld &&& 0x0A) != 0
      if shiftHeld then
        onlyUi (reduce st (.rangeSelect tileId))
      else if cmdOrCtrlHeld || st.tab == .camera then
        onlyUi (reduce st (.toggleSelect tileId))
      else
        openTile st tileId
    else if eid >= Ui.idPaletteActionBase && eid < Ui.idPaletteActionBase + 20 then
      let idx := eid - Ui.idPaletteActionBase
      let st0 := { st with paletteOpen := false }
      match idx with
      | 0 => withCmd st0 (.scanCamera "usb")
      | 1 => withCmd st0 (.importCamera "auto" st.format none [])
      | 2 => withCmd st0 (.importCamera "auto" st.format none [])
      | 3 => withCmd st0 (.scanCamera "ble-wifi")
      | 4 => onlyUi (reduce st0 (.switchTab .camera))
      | 5 => onlyUi (reduce st0 (.switchTab .imported))
      | 6 => onlyUi (reduce st0 .toggleTheme)
      | 7 => onlyUi (reduce st0 (.switchPage .recipes))
      | 8 => onlyUi (reduce st0 (.switchPage .backup))
      | 9 => onlyUi (reduce st0 (.switchPage .diagnostics))
      | 10 => withCmd st0 (.runArchiveB2 true)
      | 11 => withCmd st0 .refreshAll
      | _ => onlyUi st0
    else
      (m, none)
  | .scroll _ _ _ dy =>
    if st.viewerTileId.isSome || st.paletteOpen then (m, none)
    else
      let limit := (rt.scrollRegions.find? (·.id == Ui.idGridScroll)).map (·.limitY) |>.getD 0
      let step := dy * 6
      let nextInt := Int.ofNat st.scrollYSub + step
      let clamped := if nextInt < 0 then 0 else min limit nextInt.toNat
      if clamped == st.scrollYSub then (m, none)
      else onlyUi { st with scrollYSub := clamped }
  | .scrollTo _ off =>
    onlyUi { st with scrollYSub := off }
  | .key sym mods .pressed =>
    let symBit : UInt32 :=
      if sym == 0xFFE1 || sym == 0xFFE2 then 0x01
      else if sym == 0xFFE3 || sym == 0xFFE4 then 0x02
      else if sym == 0xFFEB || sym == 0xFFEC then 0x08
      else 0
    let nextMods := mods ||| symBit
    let st := { st with modsHeld := nextMods }
    let hasSuperOrCtrl := (nextMods &&& 0x0A) != 0
    if symBit != 0 then
      onlyUi st none
    else if sym == 0xFF1B then -- Escape
      onlyUi (reduce st .escape)
    else if hasSuperOrCtrl && (sym == 0x61 || sym == 0x41) && st.viewerTileId.isNone then -- Cmd/Ctrl+A
      onlyUi (reduce st .selectAllActive)
    else if sym == 0xFF51 && st.viewerTileId.isSome then -- Left arrow
      let s1 := reduce st (.stepViewer (-1))
      match s1.viewerTileId with | some id => openTile s1 id | none => onlyUi s1
    else if sym == 0xFF53 && st.viewerTileId.isSome then -- Right arrow
      let s1 := reduce st (.stepViewer 1)
      match s1.viewerTileId with | some id => openTile s1 id | none => onlyUi s1
    else if (sym == 0x66 || sym == 0x46 || sym == 0x20) && st.viewerTileId.isSome then -- F or Space
      toggleViewerLike st
    else if hasSuperOrCtrl && (sym == 0x6B || sym == 0x4B) then -- Cmd/Ctrl+K
      onlyUi (if st.paletteOpen then reduce st .escape else reduce st .openPalette)
    else if hasSuperOrCtrl && (sym == 0x62 || sym == 0x42) then -- Cmd/Ctrl+B
      onlyUi (reduce st .toggleSidebar)
    else if sym == 0x74 || sym == 0x54 then -- T
      onlyUi (reduce st .toggleTheme)
    else if sym == 0x69 || sym == 0x49 then -- I
      if st.viewerTileId.isSome then onlyUi (reduce st .toggleInspector)
      else
        let selHandles :=
          if st.tab == .camera && !st.selectedIds.isEmpty then
            (st.cameraTiles.filter (fun t => st.selectedIds.contains t.id && t.handle > 0)).map (·.handle)
          else []
        withCmd { st with previewRunning := false, selectedIds := [] } (.importCamera "auto" st.format none selHandles)
    else if sym == 0x73 || sym == 0x53 then -- S
      withCmd st (.scanCamera "usb")
    else if sym == 0x31 then -- 1
      onlyUi (reduce st (.switchTab .camera))
    else if sym == 0x32 then -- 2
      onlyUi (reduce st (.switchTab .imported))
    else if sym == 0x2B || sym == 0x3D then -- + / =
      onlyUi (reduce st (.zoomBy 30))
    else if sym == 0x2D then -- -
      onlyUi (reduce st (.zoomBy (-30)))
    else if sym == 0xFFC2 then -- F5
      withCmd st .refreshAll
    else
      onlyUi st none
  | .key sym mods .released =>
    let symBit : UInt32 :=
      if sym == 0xFFE1 || sym == 0xFFE2 then 0x01
      else if sym == 0xFFE3 || sym == 0xFFE4 then 0x02
      else if sym == 0xFFEB || sym == 0xFFEC then 0x08
      else 0
    let nextMods := (mods ||| st.modsHeld) &&& (~~~symBit)
    onlyUi { st with modsHeld := nextMods } none
  | .windowFocus false =>
    onlyUi { st with modsHeld := 0 } none
  | .pointerMove _ _ | .pointerLeave =>
    (m, some vp)
  | .resize _ _ | .scale _ =>
    (m, some vp)
  | _ => (m, none)

def runSelfTest : IO UInt32 := do
  let s0 := initialDemoState .dark
  let s1 := reduce s0 .openPalette
  let s2 := reduce s1 .escape
  if s2.paletteOpen then
    IO.eprintln "FAIL: escape did not close palette"
    return 1
  let s3 := reduce s2 (.zoomBy 500)
  if s3.rowHeightPx != maxRowHeightPx then
    IO.eprintln s!"FAIL: zoom clamp expected {maxRowHeightPx}, got {s3.rowHeightPx}"
    return 1
  let placed := layoutJustifiedGrid s0.importedTiles 190 8 900
  if placed.length != s0.importedTiles.length then
    IO.eprintln "FAIL: justified grid dropped tiles"
    return 1
  let s4 := reduce s3 (.toggleLike "DSCF4418")
  if !s4.likedStems.contains "DSCF4418" then
    IO.eprintln "FAIL: toggleLike did not star DSCF4418"
    return 1
  let s5 := reduce s4 (.toggleLike "DSCF4418")
  if s5.likedStems.contains "DSCF4418" then
    IO.eprintln "FAIL: second toggleLike did not unstar DSCF4418"
    return 1
  IO.println s!"fuji-bridge-desktop self-test ok (tiles={placed.length}, darkBg={palette .dark |>.bg}, lightBg={palette .light |>.bg})"
  return 0

def main (args : List String) : IO UInt32 := do
  if args.contains "--self-test" then
    return ← runSelfTest
  let baseCfg := Runtime.parseRuntimeArgs args
  let mode : ThemeMode := if baseCfg.darkTheme then .dark else .light
  -- Use Vulkan WSI `vkPresent` by default so real RGBA8 photos (`Prim.image`) render cleanly
  -- via zero-copy Vulkan 1.3 swapchain with automatic `wl_shm` fallback.
  let gpuMode := match baseCfg.gpuMode with
    | .auto => .present
    | other => other
  let rcfg : Runtime.RuntimeConfig :=
    { baseCfg with
      title := "Fuji Bridge"
      gpuMode := gpuMode
      fontPattern := "IBM Plex Sans,Inter,sans-serif" }

  if let some outPath := rcfg.headlessGolden then
    let initSt := initialDemoState mode
    let rt0 ← Runtime.initRuntime { rcfg with headless := true } initSt
    let rt1 ← Runtime.stepFrameWithRegions rt0 (fun _ s _ => (s, none)) Ui.buildFrame
    if let some parent := outPath.parent then
      IO.FS.createDirAll parent
    Vulkan.writeFramebufferPNG rt1.vulkan outPath
    Runtime.shutdownRuntime rt1
    IO.println s!"wrote golden {outPath} ({rcfg.width}x{rcfg.height}, theme={reprStr mode})"
    return 0

  -- Interactive live Wayland window!
  try
    let initModel : LiveModel := { ui := initialLiveState mode }
    let rt0 ← Runtime.openWindowRuntime rcfg "fuji-bridge" initModel
    let qRef ← IO.mkRef (#[] : Array BgUpdate)
    let cacheRef ← IO.mkRef ({} : ImageCache)

    let rt ← Runtime.withProducerWake fun wakeFd notify => do
      -- Kick off initial async load of local library + USB/BLE camera detection
      spawnCommand .refreshAll qRef cacheRef notify
      Runtime.runWindow rt0
        handleEvent
        (fun rt => do
          let cache ← cacheRef.get
          let rtUi : Runtime.RuntimeState FujiState :=
            { app := rt.app.ui
              wayland := rt.wayland
              vulkan := rt.vulkan
              atlas :=
                if rt.atlas.imagesGen != cache.gen then
                  { rt.atlas with images := cache.buffers, imagesGen := cache.gen }
                else rt.atlas
              primaryFont := rt.primaryFont
              monoFont := rt.monoFont
              boldFont := rt.boldFont
              mediumFont := rt.mediumFont
              semiboldFont := rt.semiboldFont
              focus := rt.focus
              focusVisible := rt.focusVisible
              windowFocused := rt.windowFocused
              hoveredEntity := rt.hoveredEntity
              hitRegions := rt.hitRegions
              scrollRegions := rt.scrollRegions
              activeScrollbarDrag := rt.activeScrollbarDrag
              focusableOrder := rt.focusableOrder
              pressedEntity := rt.pressedEntity }
          Ui.buildFrame rtUi)
        (fun rt => do
          -- Drain pending UI commands into background worker tasks
          let mut model := rt.app
          if !model.pendingCmds.isEmpty then
            for c in model.pendingCmds do
              spawnCommand c qRef cacheRef notify
            model := { model with pendingCmds := [] }
          -- Drain completed background updates into UI state
          let ups ← qRef.modifyGet (fun arr => (arr, #[]))
          if ups.isEmpty then
            return (model, none)
          else
            let cache ← cacheRef.get
            let nextUi := ups.foldl (applyUpdate cache) model.ui
            return ({ model with ui := nextUi }, some rt.viewportDeviceRect))
        (fun _ => true)
        (fun _ _ _ => none)
        (some wakeFd)
        (fun m => !m.pendingCmds.isEmpty)
    Runtime.shutdownRuntime rt
    return 0
  catch e =>
    IO.eprintln s!"fuji-bridge-desktop: cannot open Wayland window: {e}"
    return 1

end FujiDesktop

def main := FujiDesktop.main
