import LeanUI.Defs
import LeanUI.Kernel
import LeanUI.Text
import LeanUI.Vulkan
import LeanUI.Runtime
import LeanUI.Kit
import Std.Data.HashMap
import FujiDesktop.Theme
import FujiDesktop.State
import FujiDesktop.GridLayout
import FujiDesktop.Rpc
import FujiDesktop.Ui
/-!
# FujiDesktop.Main — Pure Lean 4 `LeanUI.Kit` Wayland + Vulkan application for Fuji Bridge v2

Migrated onto `Th0rgal/lean-ui` (`LeanUI.Kit` + `LeanUI.Kit.Media` + `LeanUI.Kit.Selection`):
- Zero vendored `LeanUI/` or C shims; `78%` (`0x121313C7`) Dark / `86%` (`0xF6F6F4DB`) Light frosted
  sidebar alpha; canonical `Michelangelus` editorial serif triad; live XDG Desktop Portal theme sync.
- Resizable `220px` (`160..420px`, `±4px` divider grab & double-click reset) `AppShell` + `35px` topbars.
- `TwoTierImageBank` Slot-0 Thumbnail Sheet so camera previews & imported shots render in full color on
  hardware Vulkan 1.3 GPU + CPU.
- `LeanUI.Kit.SelectionState Nat` Shift-click range & Cmd/Ctrl-click toggle selection for batch RAW/JPEG
  USB-C & Wi-Fi imports + theme-adaptive 2-level `LeanUI.Kit.ContextMenu` and `560px` `CommandPalette`.
-/
namespace FujiDesktop

open LeanUI
open LeanUI.Kit
open LeanUI.Kit.Theme
open LeanUI.Kit.SidebarTree
open LeanUI.Kit.ContextMenu
open LeanUI.Kit.CommandPalette
open LeanUI.Kit.Media
open LeanUI.Kit.AppShell
open LeanUI.Kit.ShellController

private def demoTiles : List PhotoTile :=
  [ { id := 101, stem := "DSCF4418", widthPx := 6000, heightPx := 4000, hasJpeg := true, hasRaw := true, archivedB2 := true, recipeFilm := "Classic Chrome", handle := 1001, liked := true }
  , { id := 102, stem := "DSCF4419", widthPx := 4000, heightPx := 6000, hasJpeg := true, hasRaw := false, archivedB2 := true, recipeFilm := "Nostalgic Neg.", handle := 1002 }
  , { id := 103, stem := "DSCF4420", widthPx := 6000, heightPx := 4000, hasJpeg := true, hasRaw := true, archivedB2 := false, recipeFilm := "Acros + Ye", handle := 1003 }
  , { id := 104, stem := "DSCF4421", widthPx := 6000, heightPx := 3375, hasJpeg := false, hasRaw := true, archivedB2 := false, recipeFilm := "Reala Ace", handle := 1004 }
  , { id := 105, stem := "DSCF4422", widthPx := 6000, heightPx := 4000, hasJpeg := true, hasRaw := true, archivedB2 := true, recipeFilm := "Classic Neg.", handle := 1005, liked := true }
  , { id := 106, stem := "DSCF4425", widthPx := 4800, heightPx := 6000, hasJpeg := true, hasRaw := true, archivedB2 := false, recipeFilm := "Velvia", handle := 1006 }
  ]

/-- Synthesize a Fujifilm-inspired RGBA8 photographic thumbnail for `--demo` / `--headless-golden`. -/
private def makeDemoFujiImage (variant : Nat) (w h : Nat) : RasterImage := Id.run do
  let mut bytes := ByteArray.emptyWithCapacity (w * h * 4)
  let (tR, tG, tB, mR, mG, mB, bR, bG, bB, sx, sy, aR, aG, aB) :
      (Nat × Nat × Nat × Nat × Nat × Nat × Nat × Nat × Nat × Nat × Nat × Nat × Nat × Nat) :=
    match variant % 6 with
    | 0 => (42, 56, 70, 118, 126, 132, 34, 38, 42, 35, 30, 198, 184, 152) -- Classic Chrome
    | 1 => (84, 48, 42, 186, 118, 76, 36, 28, 32, 55, 44, 244, 188, 108)  -- Nostalgic Neg.
    | 2 => (38, 38, 40, 124, 124, 126, 22, 22, 24, 62, 38, 214, 214, 210) -- Acros + Ye
    | 3 => (36, 78, 108, 96, 148, 166, 26, 52, 68, 72, 34, 238, 212, 168) -- Reala Ace
    | 4 => (28, 34, 48, 138, 86, 68, 30, 26, 28, 68, 42, 232, 168, 96)   -- Classic Neg.
    | _ => (40, 62, 46, 126, 148, 98, 24, 34, 28, 48, 28, 228, 206, 140)  -- Velvia
  let sunX := (w * sx) / 100
  let sunY := (h * sy) / 100
  let horizonY := (h * 58) / 100
  for y in [0:h] do
    let inSky := y < horizonY
    for x in [0:w] do
      let (baseR, baseG, baseB) :=
        if inSky then
          let t := (y * 255) / max 1 horizonY
          ((tR * (255 - t) + mR * t) / 255,
           (tG * (255 - t) + mG * t) / 255,
           (tB * (255 - t) + mB * t) / 255)
        else
          let dy := y - horizonY
          let span := max 1 (h - horizonY)
          let t := (dy * 255) / span
          let ridge := ((x * 7 + variant * 19) % 23) / 3
          if dy < 8 + ridge then (bR / 2 + 12, bG / 2 + 12, bB / 2 + 14)
          else
            ((mR * (255 - t) + bR * t) / 255,
             (mG * (255 - t) + bG * t) / 255,
             (mB * (255 - t) + bB * t) / 255)
      let dxS := if x >= sunX then x - sunX else sunX - x
      let dyS := if y >= sunY then y - sunY else sunY - y
      let dist2 := dxS * dxS + dyS * dyS
      let glow := if dist2 < 1200 then (1200 - dist2) / 14 else 0
      let grain := ((x * 13 + y * 29 + variant * 7) % 7)
      let r := min 255 (baseR + (aR * glow) / 255 + grain)
      let g := min 255 (baseG + (aG * glow) / 255 + grain)
      let b := min 255 (baseB + (aB * glow) / 255 + grain)
      bytes := bytes.push r.toUInt8 |>.push g.toUInt8 |>.push b.toUInt8 |>.push 255
  return { width := w, height := h, rgba := bytes, generation := 1 }

private def buildDemoBank : TwoTierImageBank := Id.run do
  let mut bank := TwoTierImageBank.create 64 8 256
  let mut idx := 0
  for t in demoTiles do
    let (bw, bh) :=
      if t.heightPx > t.widthPx then (160, 240)
      else if t.widthPx * 10 > t.heightPx * 16 then (256, 144)
      else (240, 160)
    bank := (bank.putThumb (Ui.tileThumbKey t) (makeDemoFujiImage idx bw bh)).1
    idx := idx + 1
  return bank

def initialDemoState (mode : ThemeMode) : FujiState :=
  { theme := mode
    page := .photos
    tab := .camera
    format := .jpgAndRaw
    filter := .all
    usbCameraName := "Fujifilm X100VI"
    b2Remote := "b2:fuji-vault"
    archivedCount := 3
    totalFiles := 6
    camera :=
      { cameraName := "Fujifilm X100VI"
        link := .usb
        batteryPct := some 84
        busy := false
        phase := "USB-C PTP · Ready"
        speedMbpsX10 := 284
        doneCount := 6
        totalCount := 6 }
    cameraTiles := demoTiles
    importedTiles := demoTiles }

def initialLiveState (mode : ThemeMode) : FujiState :=
  { theme := mode
    page := .photos
    tab := .imported
    format := .jpgAndRaw
    filter := .all
    statusMessage := "Loading library & probing camera…" }

/-- Pending background command emitted by UI interactions. -/
inductive BgCommand where
  | refreshAll
  | scanCamera (transport : String)
  | importCamera (transport : String) (format : ImportFormat) (latest : Option Nat) (onlyHandles : List Nat := []) (autoSync : Bool := true) (photosDir : String := "") (b2Remote : String := "")
  | inspectPhoto (tileId : Nat) (path : String)
  | runBackup
  | runArchiveB2 (dryRun : Bool) (photosDir : String := "")
  | offloadVerifiedRafs (dryRun : Bool) (stems : List String := [])
  | fetchRafFromB2 (filename : String)
  | openInFolio (tile? : Option PhotoTile)
  | persistSettings (autoSync : Option Bool) (fmt : Option ImportFormat)
  | pollStatusOnly
  | runCompare
  | runSpeedTest
  | stopTransfer
  | toggleFolioLike (tile : PhotoTile) (liked : Bool)
  | openInFolder (tile : PhotoTile) (photosDir : String)
  | loadThumbs (batch : List (String × Nat × Nat))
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
  | systemTheme (mode : ThemeMode)
  | message (msg : String)
  | busyFlag (busy : Bool) (phase : String)
  | b2Busy (busy : Bool)
  | thumbsLoaded

private def readRgbaFile (path : String) (w h : Nat) : IO (Option RasterImage) := do
  if path.isEmpty || w == 0 || h == 0 then return none
  try
    let bytes ← IO.FS.readBinFile path
    if bytes.size < w * h * 4 then return none
    return some ({ width := w, height := h, rgba := bytes, generation := 1 } : RasterImage)
  catch _ =>
    return none

private def loadRgbaIntoBank (bankRef : IO.Ref TwoTierImageBank) (path : String) (w h : Nat)
    (isViewer : Bool := false) : IO Bool := do
  if path.isEmpty || w == 0 || h == 0 then return false
  let cur ← bankRef.get
  if isViewer then
    if cur.hasViewer path then return true
  else
    if cur.hasThumb path then return true
  match ← readRgbaFile path w h with
  | some img =>
    bankRef.modify fun b =>
      if isViewer then (b.putViewer path img).1
      else (b.putThumb path img).1
    return true
  | none => return false

/-- Decode a prefetch batch off-thread, then commit it with one `putThumbsBatch` (one sheet CoW). -/
private def loadThumbBatchIntoBank (bankRef : IO.Ref TwoTierImageBank)
    (batch : List (String × Nat × Nat)) : IO Bool := do
  let mut loaded : Array (String × RasterImage) := #[]
  for (path, w, h) in batch do
    if let some img ← readRgbaFile path w h then
      loaded := loaded.push (path, img)
  if loaded.isEmpty then return false
  bankRef.modify fun b => b.putThumbsBatch loaded
  return true

private def attachThumbsToTiles (bankRef : IO.Ref TwoTierImageBank) (tiles : List PhotoTile) : IO (List PhotoTile) := do
  let mut pending : Array (String × Nat × Nat) := #[]
  for t in tiles do
    if pending.size < 96 && !t.thumbPath.isEmpty && t.thumbW > 0 && t.thumbH > 0 then
      pending := pending.push (t.thumbPath, t.thumbW, t.thumbH)
  let _ ← loadThumbBatchIntoBank bankRef pending.toList
  let bank ← bankRef.get
  return tiles.map fun t =>
    if !t.thumbPath.isEmpty && bank.hasThumb t.thumbPath then { t with texId := some 0 } else t

private def attachThumbsToRecipes (bankRef : IO.Ref TwoTierImageBank) (rs : List RecipeGroup) : IO (List RecipeGroup) := do
  let pending := rs.filterMap fun r =>
    if !r.thumbPath.isEmpty && r.thumbW > 0 && r.thumbH > 0 then
      some (r.thumbPath, r.thumbW, r.thumbH)
    else none
  let _ ← loadThumbBatchIntoBank bankRef pending
  let bank ← bankRef.get
  return rs.map fun r =>
    if !r.thumbPath.isEmpty && bank.hasThumb r.thumbPath then { r with texId := some 0 } else r

private def pushUpdate (qRef : IO.Ref (Array BgUpdate)) (notify : IO Unit) (u : BgUpdate) : IO Unit := do
  qRef.modify (·.push u)
  notify

private def spawnCommand (cmd : BgCommand) (qRef : IO.Ref (Array BgUpdate))
    (bankRef : IO.Ref TwoTierImageBank) (notify : IO Unit) : IO Unit := do
  let _ ← IO.asTask (prio := .dedicated) do
    match cmd with
    | .refreshAll =>
      if let .ok st ← fetchStatus then
        pushUpdate qRef notify (.status st)
      if let .ok lib ← fetchLibrary 5000 then
        let tilesWithImg ← attachThumbsToTiles bankRef lib.tiles
        pushUpdate qRef notify (.library { lib with tiles := tilesWithImg })
      if let .ok rs ← fetchRecipes then
        let rsWithImg ← attachThumbsToRecipes bankRef rs
        pushUpdate qRef notify (.recipes rsWithImg)
      if let .ok bs ← fetchBackups then
        pushUpdate qRef notify (.backups bs)
      if let .ok ds ← fetchDiagnostics then
        pushUpdate qRef notify (.diagnostics ds)
      let favStems ← fetchFolioLikedStems
      if !favStems.isEmpty then
        pushUpdate qRef notify (.folioLikedStems favStems)
    | .scanCamera tr =>
      pushUpdate qRef notify (.browseProgress true 0 0 s!"Scanning camera ({tr})…" [])
      match ← startBrowse tr none with
      | .error err =>
        pushUpdate qRef notify (.busyFlag false "Idle")
        pushUpdate qRef notify (.message s!"Scan error: {err}")
      | .ok () =>
        let mut keepPolling := true
        let mut idleTicks := 0
        while keepPolling do
          IO.sleep 350
          match ← fetchCardPreviews with
          | .ok snap =>
            let withImg ← attachThumbsToTiles bankRef snap.tiles
            pushUpdate qRef notify (.browseProgress snap.previewRunning snap.done snap.total snap.phase withImg)
            if !snap.previewRunning then
              idleTicks := idleTicks + 1
              if idleTicks >= 2 then
                keepPolling := false
                pushUpdate qRef notify (.browseDone s!"Loaded {withImg.length} camera shots" withImg)
            else idleTicks := 0
          | .error _ =>
            idleTicks := idleTicks + 1
            if idleTicks >= 4 then keepPolling := false
      if let .ok st ← fetchStatus then pushUpdate qRef notify (.status st)
    | .importCamera tr fmt latest onlyHandles autoSync photosDir b2Remote =>
      let label :=
        if !onlyHandles.isEmpty then s!"Direct import ({onlyHandles.length} selected)…"
        else s!"Importing ({tr})…"
      pushUpdate qRef notify (.busyFlag true label)
      match ← triggerImport tr fmt latest onlyHandles with
      | .ok msg =>
        pushUpdate qRef notify (.busyFlag false "Done")
        pushUpdate qRef notify (.message msg.trimAscii.toString)
        if let .ok lib ← fetchLibrary 5000 then
          let withImg ← attachThumbsToTiles bankRef lib.tiles
          pushUpdate qRef notify (.library { lib with tiles := withImg })
        if let .ok rs ← fetchRecipes then
          let rsWithImg ← attachThumbsToRecipes bankRef rs
          pushUpdate qRef notify (.recipes rsWithImg)
        if autoSync then
          -- 1. Hand off to Folio Photos immediately so shots appear in Folio Desktop & Android within seconds
          let _ ← syncFolioLibrary photosDir
          -- 2. Archive new JPEG/RAF + SHA256SUMS to Backblaze B2 when configured
          if !b2Remote.isEmpty then
            pushUpdate qRef notify (.b2Busy true)
            pushUpdate qRef notify (.message "Auto-syncing imported shots to Backblaze B2 & Folio…")
            match ← triggerDaemonAction #["archive-b2"] with
            | .ok b2Msg =>
              pushUpdate qRef notify (.b2Busy false)
              pushUpdate qRef notify (.message b2Msg.trimAscii.toString)
              if let .ok lib ← fetchLibrary 5000 then
                let withImg ← attachThumbsToTiles bankRef lib.tiles
                pushUpdate qRef notify (.library { lib with tiles := withImg })
            | .error err =>
              pushUpdate qRef notify (.b2Busy false)
              pushUpdate qRef notify (.message s!"B2 auto-sync: {err}")
      | .error err =>
        pushUpdate qRef notify (.busyFlag false "Stopped")
        pushUpdate qRef notify (.message s!"Import error: {err}")
      if let .ok st ← fetchStatus then pushUpdate qRef notify (.status st)
    | .inspectPhoto tileId path =>
      if let .ok det ← fetchPhotoDetails path 1400 then
        let _ ← loadRgbaIntoBank bankRef det.rgbaPath det.width det.height true
        pushUpdate qRef notify (.viewerLoaded tileId det)
    | .runBackup =>
      pushUpdate qRef notify (.busyFlag true "Backing up camera settings over BLE…")
      match ← triggerDaemonAction #["backup"] with
      | .ok msg =>
        pushUpdate qRef notify (.busyFlag false "Backup saved")
        pushUpdate qRef notify (.message msg.trimAscii.toString)
        if let .ok bs ← fetchBackups then pushUpdate qRef notify (.backups bs)
      | .error err =>
        pushUpdate qRef notify (.busyFlag false "Idle")
        pushUpdate qRef notify (.message s!"Backup error: {err}")
    | .runArchiveB2 dry photosDir =>
      pushUpdate qRef notify (.b2Busy true)
      pushUpdate qRef notify (.message (if dry then "Checking B2 archive (dry-run)…" else "Syncing library to Backblaze B2 & Folio…"))
      if !dry then
        let _ ← syncFolioLibrary photosDir
      let args := if dry then #["archive-b2", "--dry-run"] else #["archive-b2"]
      match ← triggerDaemonAction args with
      | .ok msg =>
        pushUpdate qRef notify (.b2Busy false)
        pushUpdate qRef notify (.message msg.trimAscii.toString)
        if !dry then
          if let .ok lib ← fetchLibrary 5000 then
            let withImg ← attachThumbsToTiles bankRef lib.tiles
            pushUpdate qRef notify (.library { lib with tiles := withImg })
      | .error err =>
        pushUpdate qRef notify (.b2Busy false)
        pushUpdate qRef notify (.message s!"B2: {err}")
    | .offloadVerifiedRafs dry stems =>
      pushUpdate qRef notify (.b2Busy true)
      pushUpdate qRef notify (.message "Verifying B2 SHA-256 before freeing local RAFs…")
      match ← offloadVerifiedRafs dry stems with
      | .ok msg =>
        pushUpdate qRef notify (.b2Busy false)
        pushUpdate qRef notify (.message msg.trimAscii.toString)
        if let .ok lib ← fetchLibrary 5000 then
          let withImg ← attachThumbsToTiles bankRef lib.tiles
          pushUpdate qRef notify (.library { lib with tiles := withImg })
      | .error err =>
        pushUpdate qRef notify (.b2Busy false)
        pushUpdate qRef notify (.message s!"RAF offload: {err}")
    | .fetchRafFromB2 filename =>
      pushUpdate qRef notify (.b2Busy true)
      pushUpdate qRef notify (.message s!"Downloading {filename} from Backblaze B2…")
      match ← fetchRafFromB2 filename with
      | .ok msg =>
        pushUpdate qRef notify (.b2Busy false)
        pushUpdate qRef notify (.message msg.trimAscii.toString)
        if let .ok lib ← fetchLibrary 5000 then
          let withImg ← attachThumbsToTiles bankRef lib.tiles
          pushUpdate qRef notify (.library { lib with tiles := withImg })
      | .error err =>
        pushUpdate qRef notify (.b2Busy false)
        pushUpdate qRef notify (.message s!"Fetch RAF: {err}")
    | .openInFolio tile? =>
      match ← openInFolio tile? with
      | .ok msg => pushUpdate qRef notify (.message msg)
      | .error err => pushUpdate qRef notify (.message s!"Folio: {err}")
    | .persistSettings autoSync fmt =>
      persistDaemonSettings autoSync fmt
    | .pollStatusOnly =>
      if let .ok st ← fetchStatus then
        pushUpdate qRef notify (.status st)
    | .runCompare =>
      pushUpdate qRef notify (.busyFlag true "Running VirtualBody fault compare…")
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
      pushUpdate qRef notify (.busyFlag true "Running USB PTP speed benchmark…")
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
    | .openInFolder tile photosDir =>
      match ← openInFolder tile photosDir with
      | .ok msg => pushUpdate qRef notify (.message msg)
      | .error err => pushUpdate qRef notify (.message s!"Open folder: {err}")
    | .loadThumbs batch =>
      let anyLoaded ← loadThumbBatchIntoBank bankRef batch
      if anyLoaded then
        pushUpdate qRef notify .thumbsLoaded

private def applyUpdate (st : FujiState) (u : BgUpdate) : FujiState :=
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
      autoSyncEnabled := s.autoSync
      format := ImportFormat.fromCliArg s.importFormat
      b2SyncBusy := s.b2Syncing || st.b2SyncBusy
      b2Done := s.b2Done
      b2Total := s.b2Total
      b2SpeedMbpsX10 := s.b2SpeedMbpsX10
      b2LastError := s.b2LastError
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
      offloadedRafsCount := l.offloadedRafs
      offloadableRafBytes := l.offloadableRafBytes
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
      camera := { st.camera with busy := running || st.camera.busy, phase := ph, doneCount := done, totalCount := total }
      statusMessage := if running then s!"Streaming previews ({tilesWithLikes.length}) · Shift/Cmd-click to select" else st.statusMessage }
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
      { st with viewerTexKey := det.rgbaPath, viewerRecipeRows := det.recipeRows, viewerExifRows := det.exifRows }
    else st
  | .folioLikedStems stems =>
    let merged := stems.foldl (fun acc s => let k := s.toUpper; if acc.contains k then acc else k :: acc) st.likedStems
    let upd (ts : List PhotoTile) := ts.map fun t => { t with liked := t.liked || merged.contains t.stem.toUpper }
    { st with likedStems := merged, importedTiles := upd st.importedTiles, cameraTiles := upd st.cameraTiles }
  | .systemTheme mode => { st with theme := mode }
  | .message m => { st with statusMessage := m }
  | .busyFlag busy ph =>
    { st with camera := { st.camera with busy := busy, phase := ph }, statusMessage := ph }
  | .b2Busy busy =>
    { st with b2SyncBusy := busy }
  | .thumbsLoaded => st

private structure GridCacheEntry where
  tab : GalleryTab := .imported
  filter : LibraryFilter := .all
  rowHeightPx : Nat := 0
  gridW : Nat := 0
  tileCount : Nat := 0
  firstId : Nat := 0
  lastId : Nat := 0
  data : Ui.CachedGridData := { placed := #[], totalContentH := 0, tilesById := {} }

private def getOrComputeGridCache (cacheRef : IO.Ref GridCacheEntry) (st : FujiState)
    (gridW : Nat) : IO Ui.CachedGridData := do
  let visible := activeTiles st
  let n := visible.length
  let fId := visible.head?.map (·.id) |>.getD 0
  let lId := visible.getLast?.map (·.id) |>.getD 0
  let cur ← cacheRef.get
  if cur.tab == st.tab && cur.filter == st.filter && cur.rowHeightPx == st.rowHeightPx &&
     cur.gridW == gridW && cur.tileCount == n && cur.firstId == fId && cur.lastId == lId then
    return cur.data
  let placed := (layoutJustifiedGrid visible st.rowHeightPx 10 gridW).toArray
  let totalH := placed.foldl (fun acc p => max acc (p.y + p.h + 24)) 0
  let mut mp : Std.HashMap Nat PhotoTile := {}
  for t in visible do
    mp := mp.insert t.id t
  let data : Ui.CachedGridData := { placed := placed, totalContentH := totalH, tilesById := mp }
  cacheRef.set {
    tab := st.tab, filter := st.filter, rowHeightPx := st.rowHeightPx,
    gridW := gridW, tileCount := n, firstId := fId, lastId := lId, data := data
  }
  return data

private structure SidebarCacheEntry where
  usbName : String := ""
  bleName : String := ""
  cameraName : String := ""
  link : LinkKind := .none
  busy : Bool := false
  doneCount : Nat := 0
  totalCount : Nat := 0
  batteryPct : Option Nat := none
  camLen : Nat := 0
  impLen : Nat := 0
  recLen : Nat := 0
  bakLen : Nat := 0
  autoSyncEnabled : Bool := true
  b2SyncBusy : Bool := false
  b2Remote : String := ""
  archivedCount : Nat := 0
  unarchCount : Nat := 0
  offloadedRafsCount : Nat := 0
  offloadableRafBytes : Nat := 0
  rows : Array SidebarRow := #[]

private def getOrComputeSidebarRows (cacheRef : IO.Ref SidebarCacheEntry) (st : FujiState) :
    IO (Array SidebarRow) := do
  let unarchCount := (st.importedTiles.filter (fun t => !t.archivedB2)).length
  let cur ← cacheRef.get
  if !cur.rows.isEmpty &&
     cur.usbName == st.usbCameraName && cur.bleName == st.bleCameraName &&
     cur.cameraName == st.camera.cameraName && cur.link == st.camera.link &&
     cur.busy == st.camera.busy && cur.doneCount == st.camera.doneCount &&
     cur.totalCount == st.camera.totalCount && cur.batteryPct == st.camera.batteryPct &&
     cur.camLen == st.cameraTiles.length && cur.impLen == st.importedTiles.length &&
     cur.recLen == st.recipes.length && cur.bakLen == st.backups.length &&
     cur.autoSyncEnabled == st.autoSyncEnabled && cur.b2SyncBusy == st.b2SyncBusy &&
     cur.b2Remote == st.b2Remote && cur.archivedCount == st.archivedCount &&
     cur.unarchCount == unarchCount && cur.offloadedRafsCount == st.offloadedRafsCount &&
     cur.offloadableRafBytes == st.offloadableRafBytes then
    return cur.rows
  let rows := Ui.buildFujiSidebarRows st
  cacheRef.set {
    usbName := st.usbCameraName, bleName := st.bleCameraName,
    cameraName := st.camera.cameraName, link := st.camera.link,
    busy := st.camera.busy, doneCount := st.camera.doneCount,
    totalCount := st.camera.totalCount, batteryPct := st.camera.batteryPct,
    camLen := st.cameraTiles.length, impLen := st.importedTiles.length,
    recLen := st.recipes.length, bakLen := st.backups.length,
    autoSyncEnabled := st.autoSyncEnabled, b2SyncBusy := st.b2SyncBusy,
    b2Remote := st.b2Remote, archivedCount := st.archivedCount,
    unarchCount := unarchCount, offloadedRafsCount := st.offloadedRafsCount,
    offloadableRafBytes := st.offloadableRafBytes, rows := rows
  }
  return rows

instance : Inhabited ShellControllerState := ⟨{}⟩

/-- Copy live overlay flags onto the shell router, keeping the monotonic clock and a pending swallowed release. -/
private def projectFujiShell (base : ShellControllerState) (st : FujiState) : ShellControllerState :=
  { base with
    darkTheme := st.theme.isDark
    modalOpen := st.viewerTileId.isSome
    paletteOpen := st.kitPalette.isOpen || st.paletteOpen
    contextMenuOpen := st.kitContextMenu.isSome
    activeDividerDrag := st.shellLayout.resizingDivider }

private structure LiveModel where
  ui : FujiState
  shellCtrl : ShellControllerState := {}
  pendingCmds : List BgCommand := []
  lastPointerX : Int := 0
  lastPointerY : Int := 0
  lastEventMs : UInt32 := 0
  scrollOwner : Nat := 0
  gridLimitSub : SubPx := 0
  sidebarLimitSub : SubPx := 0
  pinchActive : Bool := false
  pinchStartRowHeight : Nat := 190
  lastScrollYSub : SubPx := 0
  startupAutoSyncDone : Bool := false
  lastAutoSyncMs : Nat := 0
  lastSpinnerMs : Nat := 0
  spinnerPhase : Nat := 0
  currentImages : ImageStore := #[]
  deriving Inhabited

private def activeViewerImageKey (st : FujiState) : Option String :=
  match st.viewerTileId with
  | none => none
  | some vid =>
    if !st.viewerTexKey.isEmpty then some st.viewerTexKey
    else ((activeTiles st).find? (·.id == vid)).map Ui.tileThumbKey

private def currentViewportLogical (rt : Runtime.RuntimeState LiveModel) : Int × Int :=
  let sc := rt.wayland.scale120
  let (bw, bh) := rt.wayland.deviceBufferSize
  (max 360 ((bw : Int) * (scaleDen : Int) / max 1 (sc : Int)),
   max 240 ((bh : Int) * (scaleDen : Int) / max 1 (sc : Int)))

private def handleEvent (rt : Runtime.RuntimeState LiveModel) (m : LiveModel) (ev : Event) : LiveModel × Damage :=
  let vp := rt.viewportDeviceRect
  let st := m.ui
  let (vw, vh) := currentViewportLogical rt
  let withCmd (nextUi : FujiState) (c : BgCommand) : LiveModel × Damage :=
    ({ m with ui := nextUi, pendingCmds := m.pendingCmds ++ [c] }, some vp)
  let withCmds (nextUi : FujiState) (cs : List BgCommand) : LiveModel × Damage :=
    ({ m with ui := nextUi, pendingCmds := m.pendingCmds ++ cs }, some vp)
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
  let triggerImportSelection (s : FujiState) : LiveModel × Damage :=
    let selHandles : List Nat :=
      if !s.selection.selected.isEmpty then
        ((activeTiles s).filter (fun t => s.selection.isSelected t.id && t.handle > 0)).map (·.handle)
      else []
    let msg :=
      if !selHandles.isEmpty then s!"Direct import ({selHandles.length} selected · {s.format.label})…"
      else s!"Starting full import ({s.format.label})…"
    let s1 := reduce { s with statusMessage := msg, previewRunning := false } .clearSelection
    withCmd s1 (.importCamera "auto" s.format none selHandles s.autoSyncEnabled s.photosDir s.b2Remote)

  let toggleViewerLike (s : FujiState) : LiveModel × Damage :=
    match s.viewerTileId.bind (fun vid => (activeTiles s).find? (fun t => t.id == vid)) with
    | some t =>
      let s1 := reduce s (.toggleLike t.stem)
      let nextLiked := s1.likedStems.contains t.stem.toUpper
      let msg := s!"{if nextLiked then "Starring" else "Unstarring"} {t.stem} in Folio Photos…"
      withCmd { s1 with statusMessage := msg } (.toggleFolioLike t nextLiked)
    | none => (m, none)

  let executePaletteItem (s0 : FujiState) (it : PaletteItem) : LiveModel × Damage :=
    let s := { s0 with paletteOpen := false, kitPalette := s0.kitPalette.close }
    if it.id == "cmd:scanUsb" then withCmd { s with statusMessage := "Scanning camera over USB-C…" } (.scanCamera "usb")
    else if it.id == "cmd:import" then triggerImportSelection s
    else if it.id == "cmd:bleWifi" then withCmd { s with statusMessage := "Waking camera over BLE → Wi-Fi…" } (.scanCamera "ble-wifi")
    else if it.id == "tab:camera" then onlyUi (reduce { s with page := .photos } (.switchTab .camera))
    else if it.id == "tab:imported" then onlyUi (reduce { s with page := .photos } (.switchTab .imported))
    else if it.id == "cmd:selectAll" then onlyUi (reduce s .selectAllActive)
    else if it.id == "cmd:theme" then onlyUi (reduce s .toggleTheme)
    else if it.id == "page:recipes" then onlyUi (reduce s (.switchPage .recipes))
    else if it.id == "page:backup" then onlyUi (reduce s (.switchPage .backup))
    else if it.id == "page:diag" then onlyUi (reduce s (.switchPage .diagnostics))
    else if it.id == "cmd:b2" then withCmd s (.runArchiveB2 false s.photosDir)
    else if it.id == "cmd:b2Dry" then withCmd s (.runArchiveB2 true s.photosDir)
    else if it.id == "cmd:offloadRafs" then withCmd s (.offloadVerifiedRafs false [])
    else if it.id == "cmd:toggleAutoSync" then
      let s1 := reduce s .toggleAutoSync
      withCmd s1 (.persistSettings (some s1.autoSyncEnabled) none)
    else if it.id == "cmd:openFolio" then
      let sel? := s.selection.primary.orElse (fun _ => s.selection.selected.head?)
        |>.bind (fun tid => (activeTiles s).find? (·.id == tid))
      withCmd s (.openInFolio sel?)
    else if it.id == "cmd:refresh" then withCmd { s with statusMessage := "Refreshing…" } .refreshAll
    else if it.id.startsWith "open:" then
      match (it.id.drop 5).toString.toNat? with
      | some tid => openTile s tid
      | none => onlyUi s
    else onlyUi s

  let openTileFolder (s : FujiState) (tileId? : Option Nat) : LiveModel × Damage :=
    let target? :=
      tileId?.bind (fun tid => (activeTiles s).find? (·.id == tid))
        |>.orElse (fun _ =>
          s.selection.primary.orElse (fun _ => s.selection.selected.head?)
            |>.bind (fun tid => (activeTiles s).find? (·.id == tid)))
    match target? with
    | some t => withCmd { s with statusMessage := s!"Opening {t.stem} in file explorer…" } (.openInFolder t s.photosDir)
    | none => (m, none)

  let executeContextAction (s0 : FujiState) (it : MenuItem) : LiveModel × Damage :=
    let s := { s0 with kitContextMenu := none }
    if it.id == "ctx:import" then triggerImportSelection s
    else if it.id == "fmt:jpg" then onlyUi (reduce s (.setFormat .jpgOnly))
    else if it.id == "fmt:both" then onlyUi (reduce s (.setFormat .jpgAndRaw))
    else if it.id == "fmt:raw" then onlyUi (reduce s (.setFormat .rawOnly))
    else if it.id == "ctx:open" then
      match s.selection.primary.orElse (fun _ => s.selection.selected.head?) with
      | some tid => openTile s tid
      | none => onlyUi s
    else if it.id == "ctx:openFolio" then
      let sel? := s.selection.primary.orElse (fun _ => s.selection.selected.head?)
        |>.bind (fun tid => (activeTiles s).find? (·.id == tid))
      withCmd s (.openInFolio sel?)
    else if it.id == "ctx:openFolder" then
      openTileFolder s none
    else if it.id == "ctx:like" then
      let targets := (activeTiles s).filter (fun t => s.selection.isSelected t.id)
      let s1 := targets.foldl (fun acc t => reduce acc (.toggleLike t.stem)) s
      let cmds := targets.map fun t => BgCommand.toggleFolioLike t (s1.likedStems.contains t.stem.toUpper)
      withCmds s1 cmds
    else if it.id == "ctx:scanUsb" then withCmd s (.scanCamera "usb")
    else if it.id == "ctx:bleWifi" then withCmd s (.scanCamera "ble-wifi")
    else if it.id == "ctx:b2" then withCmd s (.runArchiveB2 false s.photosDir)
    else if it.id == "ctx:offloadRaf" then
      let stems := ((activeTiles s).filter (fun t => s.selection.isSelected t.id && t.hasRaw && t.archivedB2)).map (·.stem)
      withCmd s (.offloadVerifiedRafs false stems)
    else if it.id == "ctx:fetchRaf" then
      let target? := s.selection.primary.orElse (fun _ => s.selection.selected.head?)
        |>.bind (fun tid => (activeTiles s).find? (·.id == tid))
      match target? with
      | some t =>
        let fname := if !t.rawB2Name.isEmpty then t.rawB2Name else s!"{t.stem}.RAF"
        withCmd s (.fetchRafFromB2 fname)
      | none => onlyUi s
    else onlyUi s

  match ev with
  | .time ms => ({ m with lastEventMs := ms }, none)
  | .text txt =>
    if st.kitContextMenu.isSome then (m, none)
    else if st.kitPalette.isOpen then
      let kp := st.kitPalette.insertText txt
      onlyUi { st with kitPalette := kp, paletteQuery := kp.query }
    else (m, none)
  | .preedit pre cb ce =>
    if st.kitContextMenu.isSome then (m, none)
    else if st.kitPalette.isOpen then
      onlyUi { st with kitPalette := st.kitPalette.setPreeditWithCaret pre cb ce }
    else (m, none)
  | .imeBatch delBefore delAfter commit pre cb ce =>
    if st.kitContextMenu.isSome then (m, none)
    else if st.kitPalette.isOpen then
      let kp := st.kitPalette.applyImeBatchWithCaret delBefore delAfter commit pre cb ce
      onlyUi { st with kitPalette := kp, paletteQuery := kp.query }
    else (m, none)

  | .activate eid =>
    if st.kitContextMenu.isSome then
      (m, none)
    else if st.kitPalette.isOpen then
      if eid >= paletteRowHitBase && eid < paletteRowHitBase + 100 then
        let filtered := st.kitPalette.filterItems (Ui.buildPaletteCatalog st)
        match filtered[eid - paletteRowHitBase]? with
        | some it => executePaletteItem st it
        | none => onlyUi (reduce st .escape)
      else if eid == paletteCardHitId then (m, none)
      else onlyUi (reduce st .escape)
    else if eid == topbarToggleHitId || eid == Ui.idBtnFocus then
      onlyUi (reduce st .toggleSidebar)
    else if eid == topbarSearchHitId || eid == Ui.idBtnPalette then
      onlyUi (if st.kitPalette.isOpen then reduce st .escape else reduce st .openPalette)
    else if eid == Ui.idTabCamera then
      onlyUi (reduce { st with page := .photos } (.switchTab .camera))
    else if eid == Ui.idTabImported then
      onlyUi (reduce { st with page := .photos } (.switchTab .imported))
    else if eid == Ui.idFilterAll then
      onlyUi (reduce st (.setFilter .all))
    else if eid == Ui.idFilterRaw then
      onlyUi (reduce st (.setFilter .rawOnly))
    else if eid == Ui.idFilterUnarch then
      onlyUi (reduce st (.setFilter .unarchivedB2))
    else if eid == Ui.idFmtJpg then
      withCmd (reduce st (.setFormat .jpgOnly)) (.persistSettings none (some .jpgOnly))
    else if eid == Ui.idFmtJpgRaw then
      withCmd (reduce st (.setFormat .jpgAndRaw)) (.persistSettings none (some .jpgAndRaw))
    else if eid == Ui.idFmtRaw then
      withCmd (reduce st (.setFormat .rawOnly)) (.persistSettings none (some .rawOnly))
    else if eid == Ui.idBtnCycleFmt then
      let nextFmt := st.format.cycle
      withCmd (reduce st (.setFormat nextFmt)) (.persistSettings none (some nextFmt))
    else if eid == Ui.idBtnOpenFolio || eid == Ui.idViewerOpenFolio then
      let target? :=
        st.viewerTileId.orElse (fun _ => st.selection.primary.orElse (fun _ => st.selection.selected.head?))
          |>.bind (fun tid => (activeTiles st).find? (·.id == tid))
      withCmd st (.openInFolio target?)
    else if eid == Ui.idBatchStar then
      let targets := (activeTiles st).filter (fun t => st.selection.isSelected t.id)
      let s1 := targets.foldl (fun acc t => reduce acc (.toggleLike t.stem)) st
      let cmds := targets.map fun t => BgCommand.toggleFolioLike t (s1.likedStems.contains t.stem.toUpper)
      withCmds s1 cmds
    else if eid == Ui.idBtnTheme then
      onlyUi (reduce st .toggleTheme)
    else if eid == Ui.idBtnZoomIn then
      onlyUi (reduce st (.zoomBy 30))
    else if eid == Ui.idBtnZoomOut then
      onlyUi (reduce st (.zoomBy (-30)))
    else if eid == Ui.idNavPhotos then
      onlyUi (reduce st (.switchPage .photos))
    else if eid == Ui.idNavRecipes then
      onlyUi (reduce st (.switchPage .recipes))
    else if eid == Ui.idNavBackup then
      onlyUi (reduce st (.switchPage .backup))
    else if eid == Ui.idNavDiagnostics then
      onlyUi (reduce st (.switchPage .diagnostics))
    else if eid == Ui.idBtnScanUsb then
      withCmd { st with statusMessage := "Scanning camera over USB-C…" } (.scanCamera "usb")
    else if eid == Ui.idBtnBleWifi then
      withCmd { st with statusMessage := "Waking camera over BLE → Wi-Fi…" } (.scanCamera "ble-wifi")
    else if eid == Ui.idBtnImport then
      triggerImportSelection st
    else if eid == Ui.idBtnStop then
      if !st.selection.selected.isEmpty && !st.previewRunning then
        onlyUi (reduce st .clearSelection)
      else
        withCmd { st with previewRunning := false } .stopTransfer
    else if eid == Ui.idBtnArchiveB2 then
      withCmd st (.runArchiveB2 false st.photosDir)
    else if eid == Ui.idBtnAutoSync then
      let s1 := reduce st .toggleAutoSync
      withCmd s1 (.persistSettings (some s1.autoSyncEnabled) none)
    else if eid == Ui.idBtnOffloadRafs then
      withCmd st (.offloadVerifiedRafs false [])
    else if eid == Ui.idBtnRefresh then
      withCmd { st with statusMessage := "Refreshing…" } .refreshAll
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
    else if eid == Ui.idViewerOpenFolder then
      openTileFolder st st.viewerTileId
    else if eid == Ui.idViewerFetchRaf then
      match st.viewerTileId.bind (fun vid => (activeTiles st).find? (·.id == vid)) with
      | some t =>
        let fname := if !t.rawB2Name.isEmpty then t.rawB2Name else s!"{t.stem}.RAF"
        withCmd st (.fetchRafFromB2 fname)
      | none => (m, none)
    else if eid == Ui.idViewerLike then
      toggleViewerLike st
    else if eid == Ui.idViewerPrev then
      let s1 := reduce st (.stepViewer (-1))
      match s1.viewerTileId with | some id => openTile s1 id | none => onlyUi s1
    else if eid == Ui.idViewerNext then
      let s1 := reduce st (.stepViewer 1)
      match s1.viewerTileId with | some id => openTile s1 id | none => onlyUi s1
    else if eid >= Ui.idTileBase then
      if st.kitContextMenu.isSome || st.viewerTileId.isSome || st.page != .photos || st.gridScroll.brakeCaptured then (m, none)
      else
        let tileId := eid - Ui.idTileBase
        if !(activeTiles st).any (·.id == tileId) then (m, none)
        else
          let shiftHeld := (st.modsHeld &&& 0x01) != 0
          let cmdOrCtrlHeld := (st.modsHeld &&& 0x0A) != 0
          if shiftHeld then
            onlyUi (reduce st (.rangeSelect tileId))
          else if cmdOrCtrlHeld || st.tab == .camera then
            onlyUi (reduce st (.toggleSelect tileId))
          else
            openTile st tileId
    else
      (m, none)

  | .pointerButton x y btn down =>
    let lx : Int := x / (subPerPx : Int)
    let ly : Int := y / (subPerPx : Int)
    let shell0 := projectFujiShell m.shellCtrl st
    let menuInside : Bool :=
      match st.kitContextMenu with
      | none => false
      | some cm =>
        (ContextMenu.primaryRect cm vw vh).contains lx ly
          || (ContextMenu.secondaryRect cm vw vh).any (·.contains lx ly)
          || (ContextMenu.tertiaryRect cm vw vh).any (·.contains lx ly)
    let paletteInside : Bool :=
      match hitTest rt.hitRegions x y with
      | some eid => eid == paletteCardHitId || (eid >= paletteRowHitBase && eid < paletteRowHitBase + 100)
      | none => false
    let insideTop :=
      if shell0.paletteOpen then paletteInside
      else if shell0.contextMenuOpen then menuInside
      else false
    let shLayout := { st.shellLayout with sidebarVisible := st.sidebarOpen }
    let onDivider := st.sidebarOpen && shLayout.nearDivider lx
    let commitShell (shell : ShellControllerState) (pair : LiveModel × Damage) : LiveModel × Damage :=
      let (m2, d) := pair
      ({ m2 with shellCtrl := shell }, d)
    if btn == 0x110 && down then
      let (shell1, tgt) := shell0.routePointerDown insideTop onDivider
      match tgt with
      | .swallowed =>
        let st1 := { st with
          kitContextMenu := if shell1.contextMenuOpen then st.kitContextMenu else none
          paletteOpen := if shell1.paletteOpen then st.paletteOpen else false
          kitPalette := if shell1.paletteOpen then st.kitPalette else st.kitPalette.close }
        commitShell shell1 (onlyUi st1)
      | .overlay =>
        if shell0.paletteOpen then
          commitShell shell1 (m, none)
        else if let some cm := st.kitContextMenu then
          let (nextMenu?, activated?) := ContextMenu.onPointerClick cm vw vh lx ly
          match activated? with
          | some it =>
            let (m2, d) := executeContextAction { st with kitContextMenu := nextMenu? } it
            commitShell { shell1 with contextMenuOpen := m2.ui.kitContextMenu.isSome } (m2, d)
          | none =>
            commitShell { shell1 with contextMenuOpen := nextMenu?.isSome }
              (onlyUi { st with kitContextMenu := nextMenu? })
        else
          commitShell shell1 (m, none)
      | .divider =>
        let (sh', consumed) := shLayout.onDividerButton lx true m.lastEventMs.toNat
        commitShell { shell1 with activeDividerDrag := sh'.resizingDivider }
          (if consumed then onlyUi { st with shellLayout := sh' } else (m, none))
      | .content =>
        let (g1, gBraked) := st.gridScroll.onPointerButtonDown true
        let (s1, sBraked) := st.sidebarScroll.onPointerButtonDown true
        commitShell shell1
          (if gBraked || sBraked then
            ({ m with ui := { st with gridScroll := g1, sidebarScroll := s1 } }, none)
           else (m, none))
    else if btn == 0x110 && !down then
      let (shell1, tgt) := shell0.routePointerUp
      match tgt with
      | .swallowed => commitShell shell1 (m, none)
      | .divider =>
        let (sh', _) := shLayout.onDividerButton lx false m.lastEventMs.toNat
        commitShell { shell1 with activeDividerDrag := false }
          (onlyUi { st with shellLayout := sh' })
      | .overlay => commitShell shell1 (m, none)
      | .content =>
        let (g1, gSw) := st.gridScroll.onPointerButtonUp true
        let (s1, sSw) := st.sidebarScroll.onPointerButtonUp true
        commitShell shell1
          (if gSw || sSw then
            ({ m with ui := { st with gridScroll := g1, sidebarScroll := s1 } }, none)
           else (m, none))
    else if btn == 0x111 && down && !shell0.hasOverlay && st.page == .photos then
      match hitTest rt.hitRegions x y with
      | some eid =>
        if eid >= Ui.idTileBase then
          let tileId := eid - Ui.idTileBase
          if !(activeTiles st).any (·.id == tileId) then (m, none)
          else
            let s1 := reduce st (.contextSelect tileId)
            let shell1 := { shell0 with contextMenuOpen := true, activeDividerDrag := false }
            commitShell shell1 (onlyUi { s1 with kitContextMenu := some (Ui.buildFujiContextMenu s1 lx ly) })
        else commitShell shell0 (onlyUi { st with kitContextMenu := none })
      | none => commitShell shell0 (onlyUi { st with kitContextMenu := none })
    else
      (m, none)

  | .pointerMove x y =>
    let lx : Int := x / (subPerPx : Int)
    let ly : Int := y / (subPerPx : Int)
    let m := { m with lastPointerX := lx, lastPointerY := ly }
    match (projectFujiShell m.shellCtrl st).routePointerMove with
    | .divider =>
      let (sh', changed) := st.shellLayout.onDividerDrag lx
      ({ m with ui := { st with shellLayout := sh' } }, if changed then some vp else none)
    | .overlay =>
      if let some cm := st.kitContextMenu then
        if st.kitPalette.isOpen || st.paletteOpen then (m, none)
        else
          let cm' := ContextMenu.onPointerMove cm vw vh lx ly
          if cm' != cm then ({ m with ui := { st with kitContextMenu := some cm' } }, some vp)
          else (m, none)
      else (m, none)
    | .swallowed => (m, none)
    | .content =>
      let gBar' := match rt.scrollRegions.find? (·.id == Ui.idGridScroll) with
        | some r => st.gridScrollbar.onPointerMoveInBounds r.bounds x y
        | none => st.gridScrollbar.onPointerLeave
      let sBar' := match rt.scrollRegions.find? (·.id == sidebarScrollId) with
        | some r => st.sidebarScrollbar.onPointerMoveInBounds r.bounds x y
        | none => st.sidebarScrollbar.onPointerLeave
      if gBar' != st.gridScrollbar || sBar' != st.sidebarScrollbar then
        ({ m with ui := { st with gridScrollbar := gBar', sidebarScrollbar := sBar' } }, some vp)
      else
        (m, none)

  | .pointerLeave =>
    let shellLeave := (projectFujiShell m.shellCtrl st).onBlurOrLeave
    let gBar' := st.gridScrollbar.onPointerLeave
    let sBar' := st.sidebarScrollbar.onPointerLeave
    let changed := gBar' != st.gridScrollbar || sBar' != st.sidebarScrollbar
    ({ m with
       shellCtrl := shellLeave
       scrollOwner := 0
       ui := { st with
         gridScroll := st.gridScroll.onScrollStop false st.nowMs
         sidebarScroll := st.sidebarScroll.onScrollStop false st.nowMs
         gridScrollbar := gBar'
         sidebarScrollbar := sBar' } },
     if changed then some vp else none)

  | .scroll x _ _ dy =>
    let isFinger := rt.wayland.axisSource == 1 || rt.wayland.axisSource == 2
    let nowMs := st.nowMs
    let ctrlOrSuper := (st.modsHeld &&& 0x0A) != 0
    match (projectFujiShell m.shellCtrl st).routeWheel with
    | .swallowed | .divider => (m, none)
    | .overlay =>
      if st.kitPalette.isOpen then
        let filtered := st.kitPalette.filterItems (Ui.buildPaletteCatalog st)
        let kp := st.kitPalette.onScroll filtered.size dy
        if kp == st.kitPalette then (m, none)
        else onlyUi { st with kitPalette := kp }
          (if kp.selectedIdx == st.kitPalette.selectedIdx then none else some vp)
      else (m, none)
    | .content =>
      if ctrlOrSuper && st.page == .photos && dy != 0 then
        let step : Int := if dy < 0 then 20 else -20
        let nextH := clampRowHeight (Int.toNat (max 0 (Int.ofNat st.rowHeightPx + step)))
        if nextH == st.rowHeightPx then (m, none)
        else onlyUi { st with rowHeightPx := nextH }
      else if st.sidebarOpen && x / (subPerPx : Int) < st.shellLayout.effectiveSidebarWidthPx then
        let sbLim := (rt.scrollRegions.find? (·.id == sidebarScrollId)).map (·.limitY) |>.getD m.sidebarLimitSub
        if sbLim == 0 then (m, none)
        else
          let sp0 := st.sidebarScroll.withLimitSub sbLim
          let sp1 := sp0.applyScrollDelta dy nowMs isFinger
          let moved := sp1.offsetSub != st.sidebarScroll.offsetSub
          let sBar := st.sidebarScrollbar.onScrollMoved moved nowMs
          let nextSt := { st with sidebarScroll := sp1, sidebarScrollbar := sBar, nowMs := nowMs }
          if moved || sBar != st.sidebarScrollbar then
            ({ m with ui := nextSt, scrollOwner := 2, sidebarLimitSub := sbLim }, some vp)
          else ({ m with ui := nextSt, scrollOwner := 2, sidebarLimitSub := sbLim }, none)
      else
        let limit := (rt.scrollRegions.find? (·.id == Ui.idGridScroll)).map (·.limitY) |>.getD m.gridLimitSub
        let sp0 := st.gridScroll.withLimitSub limit
        let sp1 := sp0.applyScrollDelta dy nowMs isFinger
        let nextOff := min limit sp1.offsetSub
        let moved := nextOff != st.scrollYSub
        let gBar := st.gridScrollbar.onScrollMoved moved nowMs
        let nextSt := { st with scrollYSub := nextOff, gridScroll := sp1, gridScrollbar := gBar, nowMs := nowMs }
        if moved || gBar != st.gridScrollbar then
          ({ m with ui := nextSt, scrollOwner := 1, gridLimitSub := limit }, some vp)
        else ({ m with ui := nextSt, scrollOwner := 1, gridLimitSub := limit }, none)

  | .scrollStop isFinger =>
    let nowMs := st.nowMs
    let modalOpen := st.kitContextMenu.isSome || st.kitPalette.isOpen || st.viewerTileId.isSome
    let gNext := st.gridScroll.onScrollStop (isFinger && !modalOpen && m.scrollOwner == 1) nowMs
    let sNext := st.sidebarScroll.onScrollStop (isFinger && !modalOpen && m.scrollOwner == 2) nowMs
    let nextSt := { st with gridScroll := gNext, sidebarScroll := sNext, nowMs := nowMs }
    ({ m with ui := nextSt, scrollOwner := 0 }, if gNext.coasting || sNext.coasting then some vp else none)

  | .scrollTo regId off =>
    let nowMs := st.nowMs
    if regId == sidebarScrollId then
      let lim := (rt.scrollRegions.find? (·.id == sidebarScrollId)).map (·.limitY) |>.getD m.sidebarLimitSub
      let sp' := st.sidebarScroll.setOffsetSub lim off
      onlyUi { st with sidebarScroll := sp', sidebarScrollbar := st.sidebarScrollbar.onScrollMoved true nowMs, nowMs := nowMs }
    else
      let lim := (rt.scrollRegions.find? (·.id == Ui.idGridScroll)).map (·.limitY) |>.getD m.gridLimitSub
      let sp' := st.gridScroll.setOffsetSub lim off
      let clamped := min lim sp'.offsetSub
      onlyUi { st with scrollYSub := clamped, gridScroll := sp', gridScrollbar := st.gridScrollbar.onScrollMoved true nowMs, nowMs := nowMs }

  | .pinchBegin _ _ _ =>
    if st.kitContextMenu.isSome || st.kitPalette.isOpen || st.page != .photos || st.viewerTileId.isSome then (m, none)
    else ({ m with pinchActive := true, pinchStartRowHeight := st.rowHeightPx }, none)

  | .pinchUpdate _ _ _ _ scaleFixed256 _ =>
    if st.kitContextMenu.isSome || st.kitPalette.isOpen || st.page != .photos || st.viewerTileId.isSome || scaleFixed256 <= 0 then
      (m, none)
    else
      let baseH := if m.pinchActive then m.pinchStartRowHeight else st.rowHeightPx
      let targetH := clampRowHeight ((baseH * scaleFixed256.toNat + 128) / 256)
      if targetH == st.rowHeightPx then
        ({ m with pinchActive := true, pinchStartRowHeight := baseH }, none)
      else
        ({ m with ui := { st with rowHeightPx := targetH }, pinchActive := true, pinchStartRowHeight := baseH }, some vp)

  | .pinchEnd _ =>
    if !m.pinchActive then (m, none)
    else ({ m with pinchActive := false }, none)

  | .modifiers mods =>
    onlyUi { st with modsHeld := mods } none

  | .key sym mods .released =>
    let symBit : UInt32 :=
      if sym == 0xFFE1 || sym == 0xFFE2 then 0x01
      else if sym == 0xFFE3 || sym == 0xFFE4 then 0x02
      else if sym == 0xFFEB || sym == 0xFFEC then 0x08
      else 0
    let shell0 := projectFujiShell m.shellCtrl st
    let (shell1, _) := shell0.routeKey false (sym == 0xFF1B) (shell0.paletteOpen && !st.kitPalette.preedit.isEmpty)
    ({ m with shellCtrl := shell1, ui := { st with modsHeld := (mods ||| st.modsHeld) &&& (~~~symBit) } }, none)

  | .key sym mods state =>
    let isRepeat := state == .repeated
    let symBit : UInt32 :=
      if sym == 0xFFE1 || sym == 0xFFE2 then 0x01
      else if sym == 0xFFE3 || sym == 0xFFE4 then 0x02
      else if sym == 0xFFEB || sym == 0xFFEC then 0x08
      else 0
    let nextMods := mods ||| symBit
    let st := { st with modsHeld := nextMods }
    let hasSuperOrCtrl := (nextMods &&& 0x0A) != 0
    let shell0 := projectFujiShell m.shellCtrl st
    let (shell1, keyTgt) := shell0.routeKey true (sym == 0xFF1B)
      (shell0.paletteOpen && !st.kitPalette.preedit.isEmpty)
    if keyTgt == .swallowed then
      let st1 :=
        if shell0.paletteOpen then
          { st with paletteOpen := false, paletteQuery := "", kitPalette := st.kitPalette.close }
        else if shell0.contextMenuOpen then
          { st with kitContextMenu := none }
        else
          { st with viewerTileId := none, viewerTexId := none, viewerTexKey := "" }
      ({ m with shellCtrl := shell1, ui := st1 }, some vp)
    else if let some cm := st.kitContextMenu then
      if shell0.paletteOpen then
        let filtered := st.kitPalette.filterItems (Ui.buildPaletteCatalog st)
        let logH : Nat := max 1 (((max 0 rt.viewportDeviceRect.h).toNat * 120) / max 1 rt.wayland.scale120)
        let pageRows := paletteMaxVisibleRows logH
        let (kpNext, activated?, palConsumed) := st.kitPalette.onKey filtered sym nextMods isRepeat pageRows
        if palConsumed then
          let s1 := { st with kitPalette := kpNext, paletteOpen := kpNext.isOpen, paletteQuery := kpNext.query }
          match activated? with
          | some it => executePaletteItem s1 it
          | none => onlyUi s1
        else
          onlyUi st none
      else
        let (nextCm, chosen?) := ContextMenu.onKey cm sym
        let s1 := { st with kitContextMenu := nextCm }
        match chosen? with
        | some it => executeContextAction s1 it
        | none => onlyUi s1
    else
      let filtered := st.kitPalette.filterItems (Ui.buildPaletteCatalog st)
    let logH : Nat := max 1 (((max 0 rt.viewportDeviceRect.h).toNat * 120) / max 1 rt.wayland.scale120)
    let pageRows := paletteMaxVisibleRows logH
    let (kpNext, activated?, palConsumed) := st.kitPalette.onKey filtered sym nextMods isRepeat pageRows
      if palConsumed then
        let s1 := { st with kitPalette := kpNext, paletteOpen := kpNext.isOpen, paletteQuery := kpNext.query }
        match activated? with
        | some it => executePaletteItem s1 it
        | none => onlyUi s1
      else if symBit != 0 then
        onlyUi st none
      else if sym == 0xFF1B then
        onlyUi (reduce st .escape)
      else if hasSuperOrCtrl && (sym == 0x61 || sym == 0x41) && st.viewerTileId.isNone then
        onlyUi (reduce st .selectAllActive)
      else if sym == 0xFF0D && st.viewerTileId.isNone && !st.selection.selected.isEmpty then
        match st.selection.primary.orElse (fun _ => st.selection.selected.head?) with
        | some tid => openTile st tid
        | none => onlyUi st none
      else if sym == 0xFF51 && st.viewerTileId.isSome then
        let s1 := reduce st (.stepViewer (-1))
        match s1.viewerTileId with | some id => openTile s1 id | none => onlyUi s1
      else if sym == 0xFF53 && st.viewerTileId.isSome then
        let s1 := reduce st (.stepViewer 1)
        match s1.viewerTileId with | some id => openTile s1 id | none => onlyUi s1
      else if (sym == 0x66 || sym == 0x46 || sym == 0x20) && st.viewerTileId.isSome then
        toggleViewerLike st
      else if sym == 0x6F || sym == 0x4F then
        openTileFolder st st.viewerTileId
      else if (sym == 0x61 || sym == 0x41) && !hasSuperOrCtrl && st.viewerTileId.isNone then
        withCmd st (.runArchiveB2 false st.photosDir)
      else if hasSuperOrCtrl && (sym == 0x62 || sym == 0x42) then
        onlyUi (reduce st .toggleSidebar)
      else if sym == 0x74 || sym == 0x54 then
        onlyUi (reduce st .toggleTheme)
      else if sym == 0x69 || sym == 0x49 then
        if st.viewerTileId.isSome then onlyUi (reduce st .toggleInspector)
        else triggerImportSelection st
      else if sym == 0x73 || sym == 0x53 then
        withCmd st (.scanCamera "usb")
      else if sym == 0x77 || sym == 0x57 then
        withCmd st (.scanCamera "ble-wifi")
      else if sym == 0x31 then
        onlyUi (reduce { st with page := .photos } (.switchTab .camera))
      else if sym == 0x32 then
        onlyUi (reduce { st with page := .photos } (.switchTab .imported))
      else if sym == 0x2B || sym == 0x3D then
        onlyUi (reduce st (.zoomBy 30))
      else if sym == 0x2D then
        onlyUi (reduce st (.zoomBy (-30)))
      else if sym == 0xFFC2 then
        withCmd st .refreshAll
      else
        onlyUi st none

  | .windowFocus false =>
    let shellBlur := (projectFujiShell m.shellCtrl st).onBlurOrLeave
    let gBar' := st.gridScrollbar.onWindowBlur
    let sBar' := st.sidebarScrollbar.onWindowBlur
    let changed := gBar' != st.gridScrollbar || sBar' != st.sidebarScrollbar
    ({ m with
       shellCtrl := shellBlur
       scrollOwner := 0
       ui := { st with
         modsHeld := 0
         gridScroll := st.gridScroll.onScrollStop false st.nowMs
         sidebarScroll := st.sidebarScroll.onScrollStop false st.nowMs
         gridScrollbar := gBar'
         sidebarScrollbar := sBar' } },
     if changed then some vp else none)
  | .resize _ _ | .scale _ =>
    (m, some vp)
  | _ => (m, none)

def runSelfTest : IO UInt32 := do
  -- 1. Verify exact `LeanUI.Kit.Theme` tokens (`78%` `0xC7` Dark, `86%` `0xDB` Light) & `Michelangelus` serif triad!
  let dark := palette .dark
  let light := palette .light
  if dark.bg != 0x141414FF || dark.bgSidebar != 0x121313C7 || dark.sidebarOpacityPct != 78 then
    IO.eprintln "FAIL: Fuji Dark palette token mismatch"
    return 1
  if light.bg != 0xFFFFFFFF || light.bgSidebar != 0xF6F6F4DB || light.sidebarOpacityPct != 86 then
    IO.eprintln s!"FAIL: Fuji Light palette token mismatch (got bgSidebar=0x{String.ofList (Nat.toDigits 16 light.bgSidebar.toNat)})"
    return 1
  if defaultFonts.uiSans != "IBM Plex Sans" || defaultFonts.editorialSerif != "Michelangelus" ||
     defaultFonts.metricsMono != "Lilex" then
    IO.eprintln s!"FAIL: Fuji font triad mismatch ({reprStr defaultFonts})"
    return 1

  -- 2. Verify Escape & zoom bounds
  let s0 := initialDemoState .dark
  let s1 := reduce s0 .openPalette
  let rt : Runtime.RuntimeState LiveModel := { app := { ui := s0 } }
  let idle := rt.stepEvent (handleEvent rt) (.pointerMove (400 * subPerPx) (200 * subPerPx))
  if idle.damage.isSome || (idle.stepEvent (handleEvent idle) .pointerLeave).damage.isSome then
    IO.eprintln "FAIL: idle background pointer events damaged the window"
    return 1
  let (_, sidebarDamage) := handleEvent
    { rt with scrollRegions := [{ id := Ui.idGridScroll, bounds := rt.viewportDeviceRect, limitY := 640 }] }
    rt.app (.scroll 0 0 0 64)
  let (pal, palDamage) := handleEvent rt { ui := s1 } (.scroll 0 0 0 (42 * subPerPx))
  if sidebarDamage.isSome || pal.ui.kitPalette.selectedIdx == s1.kitPalette.selectedIdx ||
      pal.ui.scrollYSub != s1.scrollYSub || palDamage.isNone then
    IO.eprintln "FAIL: wheel did not respect sidebar and palette routing"
    return 1
  let (sub1, sub1Dmg) := handleEvent rt { ui := s1 } (.scroll 0 0 0 (25 * subPerPx))
  let (sub2, sub2Dmg) := handleEvent rt { ui := sub1.ui } (.scroll 0 0 0 (25 * subPerPx))
  if sub1Dmg.isSome || sub1.ui.kitPalette.selectedIdx != s1.kitPalette.selectedIdx ||
      sub1.ui.kitPalette.scrollRemainder == 0 || sub2Dmg.isNone ||
      sub2.ui.kitPalette.selectedIdx == s1.kitPalette.selectedIdx then
    IO.eprintln "FAIL: sub-row palette wheel dropped scrollRemainder"
    return 1
  let s2 := reduce s1 .escape
  if s2.paletteOpen || s2.kitPalette.isOpen then
    IO.eprintln "FAIL: escape did not close palette"
    return 1
  let s3 := reduce s2 (.zoomBy 500)
  if s3.rowHeightPx != maxRowHeightPx then
    IO.eprintln s!"FAIL: zoom clamp expected {maxRowHeightPx}, got {s3.rowHeightPx}"
    return 1

  -- 3. Verify `LeanUI.Kit.SelectionState Nat` Shift-click range & Cmd/Ctrl-click toggle for batch camera import!
  let sPlain := reduce s0 (.plainSelect 101)
  let sRange := reduce sPlain (.rangeSelect 103)
  if sRange.selectedIds != [101, 102, 103] then
    IO.eprintln s!"FAIL: Shift-click rangeSelect expected [101, 102, 103], got {reprStr sRange.selectedIds}"
    return 1
  let sTog := reduce sRange (.toggleSelect 105)
  if sTog.selectedIds.length != 4 || !sTog.selection.isSelected 105 then
    IO.eprintln "FAIL: toggleSelect failed"
    return 1
  let sCtxIn := reduce sTog (.contextSelect 102)
  if sCtxIn.selectedIds.length != 4 then
    IO.eprintln "FAIL: contextSelect inside selection failed to preserve"
    return 1
  let sCtxOut := reduce sTog (.contextSelect 106)
  if sCtxOut.selectedIds != [106] then
    IO.eprintln "FAIL: contextSelect outside selection failed to clear"
    return 1

  -- Wave 6B: ContextMenu blocks wheel/activate & stale tile hit after tab switch is inert
  let sCm := { s0 with kitContextMenu := some (Ui.buildFujiContextMenu s0 100 100) }
  let rtCm : Runtime.RuntimeState LiveModel :=
    { app := { ui := sCm }, scrollRegions := [{ id := Ui.idGridScroll, bounds := rt.viewportDeviceRect, limitY := 640 }] }
  let (cmScrolled, cmDmg) := handleEvent rtCm { ui := sCm } (.scroll (500 * subPerPx) (300 * subPerPx) 0 64)
  let camOnlyId := (s0.cameraTiles.head?.map (·.id)).getD 101
  let sImportedEmpty := { (reduce s0 (.switchTab .imported)) with importedTiles := [] }
  let (staleAct, staleDmg) := handleEvent { app := { ui := sImportedEmpty } } { ui := sImportedEmpty }
    (.activate (Ui.idTileBase + camOnlyId))
  if cmDmg.isSome || cmScrolled.ui.scrollYSub != sCm.scrollYSub ||
      staleDmg.isSome || staleAct.ui.viewerTileId.isSome then
    IO.eprintln "FAIL: ContextMenu wheel or stale tab tile activation leaked"
    return 1

  -- 4. Verify justified grid, O(log N) binary search, context menu open-in-explorer, pinch zoom, & Slot-0 `TwoTierImageBank`
  let placed := layoutJustifiedGrid s0.cameraTiles 190 8 900
  if placed.length != s0.cameraTiles.length then
    IO.eprintln "FAIL: justified grid dropped tiles"
    return 1
  let placedArr := placed.toArray
  if firstVisibleTileIdx placedArr 0 != 0 || firstVisibleTileIdx placedArr 99999 != placedArr.size then
    IO.eprintln "FAIL: firstVisibleTileIdx bounds check failed"
    return 1
  let cmCheck := Ui.buildFujiContextMenu s0 100 100
  if !cmCheck.items.any (·.id == "ctx:openFolder") || !cmCheck.items.any (·.id == "ctx:openFolio") ||
     !cmCheck.items.any (·.id == "ctx:b2") then
    IO.eprintln "FAIL: context menu missing ctx:openFolder / ctx:openFolio / ctx:b2"
    return 1
  if !s0.autoSyncEnabled || (reduce s0 .toggleAutoSync).autoSyncEnabled then
    IO.eprintln "FAIL: autoSyncEnabled default/toggle check failed"
    return 1
  let offTile : PhotoTile := { id := 999, stem := "DSCF9999", widthPx := 6000, heightPx := 4000, hasJpeg := true, hasRaw := false, archivedB2 := true, rawOffloaded := true, rawB2Name := "DSCF9999.RAF" }
  if offTile.badge != "J+☁R" then
    IO.eprintln s!"FAIL: offloaded RAF badge expected J+☁R, got {offTile.badge}"
    return 1
  let sOff := { s0 with tab := .imported, importedTiles := [offTile], selection := ({} : SelectionState Nat).plainClick 999 }
  if !(Ui.buildFujiContextMenu sOff 100 100).items.any (·.id == "ctx:fetchRaf") then
    IO.eprintln "FAIL: offloaded RAF context menu missing ctx:fetchRaf"
    return 1
  let (mPinch0, _) := handleEvent rt { ui := s0 } (.pinchBegin (600 * 64) (400 * 64) 2)
  let (mPinch1, pinchDmg) := handleEvent rt mPinch0 (.pinchUpdate (600 * 64) (400 * 64) 0 0 384 0)
  if pinchDmg.isNone || mPinch1.ui.rowHeightPx <= s0.rowHeightPx then
    IO.eprintln "FAIL: touchpad pinch-to-zoom did not scale grid rowHeightPx"
    return 1
  let demoBank := buildDemoBank
  let imgStore := demoBank.toImageStore none
  if imgStore.size != 1 || imgStore[0]!.width == 0 then
    IO.eprintln "FAIL: Fuji TwoTierImageBank Slot-0 sheet empty"
    return 1

  IO.println s!"fuji-bridge-desktop self-test ok (tiles={placed.length}, serif={defaultFonts.editorialSerif}, lightSidebar=0xF6F6F4DB, rangeSelect=ok, idleDamage=0, paletteWheel=ok, pinchZoom=ok, openFolder=ok)"
  return 0

private def openExtraFonts : IO Ui.ExtraFonts := do
  let serif ← Text.openFont 6 canonicalFonts.serifFontconfig
  return { serif }

private def closeExtraFonts (f : Ui.ExtraFonts) : IO Unit := do
  Text.closeFont f.serif

private def spawnSystemThemeWatcher (initial : ThemeMode)
    (qRef : IO.Ref (Array BgUpdate)) (notify : IO Unit) : IO Unit := do
  let _ ← IO.asTask do
    let mut last := initial
    while true do
      IO.sleep 1800
      let cur ← detectSystemThemeMode last
      if cur != last then
        last := cur
        pushUpdate qRef notify (.systemTheme cur)

def main (args : List String) : IO UInt32 := do
  if args.contains "--self-test" then
    return ← runSelfTest
  let baseCfg := Runtime.parseRuntimeArgs args
  let explicitTheme := args.contains "--light" || args.contains "--dark"
  let mode : ThemeMode ←
    if args.contains "--light" then pure .light
    else if args.contains "--dark" then pure .dark
    else detectSystemThemeMode .dark
  let multiSelectFlag := args.contains "--multi-select"
  let ctxMenuFlag := args.contains "--context-menu"
  let paletteFlag := args.contains "--palette"

  let gpuMode := match baseCfg.gpuMode with
    | .auto => .present
    | other => other
  let rcfg : Runtime.RuntimeConfig :=
    { baseCfg with
      title := "Fuji Bridge"
      gpuMode := gpuMode
      fontPattern := canonicalFonts.sansFontconfig }

  if let some outPath := rcfg.headlessGolden then
    let mut initSt := initialDemoState mode
    if multiSelectFlag || ctxMenuFlag then
      initSt := reduce initSt (.plainSelect 101)
      initSt := reduce initSt (.rangeSelect 103)
      initSt := reduce initSt (.toggleSelect 105)
    if ctxMenuFlag then
      let cm0 := Ui.buildFujiContextMenu initSt 380 210
      initSt := { initSt with kitContextMenu := some { cm0 with hovered := some 1, subOpen := some 1, subHovered := some 1, inSub := true } }
    if paletteFlag then
      initSt := reduce initSt .openPalette
    let demoBank := buildDemoBank
    let imgStore := demoBank.toImageStore none
    let rt0 ← Runtime.initRuntime { rcfg with headless := true } initSt
    let extraFonts ← openExtraFonts
    let rtWithImgs := { rt0 with vulkan := { rt0.vulkan with images := imgStore } }
    let rt1 ← Runtime.stepFrameWithRegions rtWithImgs (fun _ s _ => (s, none)) fun rt =>
      Ui.buildFrame rt extraFonts demoBank 14
    if let some parent := outPath.parent then
      IO.FS.createDirAll parent
    Vulkan.writeFramebufferPNG rt1.vulkan outPath
    closeExtraFonts extraFonts
    Runtime.shutdownRuntime rt1
    IO.println s!"wrote golden {outPath} ({rcfg.width}x{rcfg.height}, theme={reprStr mode}, thumbs={demoBank.thumbs.entries.size})"
    return 0

  -- Interactive live Wayland + Vulkan window
  try
    let initModel : LiveModel := { ui := initialLiveState mode }
    let rt0 ← Runtime.openWindowRuntime rcfg "fuji-bridge" initModel
    let extraFonts ← openExtraFonts
    let qRef ← IO.mkRef (#[] : Array BgUpdate)
    let bankRef ← IO.mkRef (TwoTierImageBank.create 96 8 256)
    let gridCacheRef ← IO.mkRef ({} : GridCacheEntry)
    let sidebarCacheRef ← IO.mkRef ({} : SidebarCacheEntry)
    let thumbBatchInFlight ← IO.mkRef false

    let rt ← Runtime.withProducerWake fun wakeFd notify => do
      spawnCommand .refreshAll qRef bankRef notify
      if !explicitTheme then
        spawnSystemThemeWatcher mode qRef notify
      Runtime.runWindow rt0
        handleEvent
        (fun rt => do
          let (curStore, bank) ← bankRef.modifyGet fun b =>
            let (store, b') := b.takeImageStore (activeViewerImageKey rt.app.ui)
            ((store, b'), b')
          let (vw, _) := currentViewportLogical rt
          let sh : ShellLayoutState := { rt.app.ui.shellLayout with sidebarVisible := rt.app.ui.sidebarOpen }
          let mainW : Int := max 240 (vw - sh.effectiveSidebarWidthPx)
          let gridW : Nat := (max 160 (mainW - 36)).toNat
          let cachedGrid? ←
            if rt.app.ui.page == .photos && rt.app.ui.viewerTileId.isNone then
              some <$> getOrComputeGridCache gridCacheRef rt.app.ui gridW
            else pure none
          let cachedSbRows ← getOrComputeSidebarRows sidebarCacheRef rt.app.ui
          let rtUi : Runtime.RuntimeState FujiState :=
            { app := rt.app.ui
              wayland := rt.wayland
              vulkan := { rt.vulkan with images := curStore }
              atlas := rt.atlas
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
          Ui.buildFrame rtUi extraFonts bank rt.app.spinnerPhase cachedGrid? (some cachedSbRows))
        (fun rt => do
          let mut model := rt.app
          let mut dmg : Damage := none
          let rawNowMs ← IO.monoMsNow
          let (shellNow, nowMs) := model.shellCtrl.stepClock rawNowMs
          model := { model with shellCtrl := shellNow }
          let prevNowMs := model.ui.nowMs
          let gLim := (rt.scrollRegions.find? (·.id == Ui.idGridScroll)).map (·.limitY) |>.getD model.gridLimitSub
          let sLim := (rt.scrollRegions.find? (·.id == sidebarScrollId)).map (·.limitY) |>.getD model.sidebarLimitSub
          let gDrag := rt.activeScrollbarDrag.any (·.regionId == Ui.idGridScroll)
          let sDrag := rt.activeScrollbarDrag.any (·.regionId == sidebarScrollId)
          let prevGridOp := model.ui.gridScrollbar.opacity (gLim > 0) prevNowMs gDrag
          let prevSbOp := model.ui.sidebarScrollbar.opacity (sLim > 0) prevNowMs sDrag
          model := { model with gridLimitSub := gLim, sidebarLimitSub := sLim, ui := { model.ui with nowMs := nowMs } }
          if model.ui.gridScroll.coasting then
            let sp0 := model.ui.gridScroll.withLimitSub gLim
            let (sp1, moved) := sp0.stepCoastSub nowMs
            let nextOff := min gLim sp1.offsetSub
            let gBar := model.ui.gridScrollbar.onScrollMoved moved nowMs
            model := { model with ui := { model.ui with scrollYSub := nextOff, gridScroll := sp1, gridScrollbar := gBar } }
            if moved then dmg := some rt.viewportDeviceRect
          if model.ui.sidebarScroll.coasting then
            let sp0 := model.ui.sidebarScroll.withLimitSub sLim
            let (sp1, moved) := sp0.stepCoastSub nowMs
            let sBar := model.ui.sidebarScrollbar.onScrollMoved moved nowMs
            model := { model with ui := { model.ui with sidebarScroll := sp1, sidebarScrollbar := sBar } }
            if moved then dmg := some rt.viewportDeviceRect
          let curGridOp := model.ui.gridScrollbar.opacity (gLim > 0) nowMs gDrag
          let curSbOp := model.ui.sidebarScrollbar.opacity (sLim > 0) nowMs sDrag
          if curGridOp != prevGridOp || curSbOp != prevSbOp then
            dmg := some rt.viewportDeviceRect
          if (model.ui.camera.busy || model.ui.b2SyncBusy) && rt.windowFocused && model.ui.sidebarOpen && model.ui.viewerTileId.isNone then
            if nowMs >= model.lastSpinnerMs + 83 then
              model := { model with spinnerPhase := (model.spinnerPhase + 5) % 60, lastSpinnerMs := nowMs }
              dmg := some rt.viewportDeviceRect
          -- Periodic lightweight status poll (USB camera arrival + live daemon B2 upload progress)
          let pollIntervalMs : Nat := if model.ui.b2SyncBusy then 1200 else 5000
          if nowMs >= model.lastAutoSyncMs + pollIntervalMs then
            model := { model with lastAutoSyncMs := nowMs, pendingCmds := model.pendingCmds ++ [.pollStatusOnly] }
          -- On-demand viewport + directional thumbnail prefetching (fixes 64-tile cap on large rolls!)
          if model.ui.page == .photos && model.ui.viewerTileId.isNone then
            let busy ← thumbBatchInFlight.get
            if !busy then
              let (vw, vh) := currentViewportLogical rt
              let sh : ShellLayoutState := { model.ui.shellLayout with sidebarVisible := model.ui.sidebarOpen }
              let mainW : Int := max 240 (vw - sh.effectiveSidebarWidthPx)
              let gridW : Nat := (max 160 (mainW - 36)).toNat
              let cg ← getOrComputeGridCache gridCacheRef model.ui gridW
              if !cg.placed.isEmpty then
                let curBank ← bankRef.get
                let scrollPx : Int := (min model.ui.scrollYSub gLim) / subPerPx
                let viewH : Int := max 120 (vh - 97)
                let scrollingUp := model.ui.scrollYSub < model.lastScrollYSub
                let (lookTop, lookBot) := directionalPrefetchWindow scrollPx viewH scrollingUp
                let startIdx := firstVisibleTileIdx cg.placed lookTop
                let mut missing : Array (String × Nat × Nat) := #[]
                for idx in [startIdx:cg.placed.size] do
                  let p := cg.placed[idx]!
                  if (p.y : Int) > lookBot || missing.size >= 24 then break
                  if let some t := cg.tilesById.get? p.id then
                    if !t.thumbPath.isEmpty && t.thumbW > 0 && t.thumbH > 0 && !curBank.hasThumb t.thumbPath then
                      missing := missing.push (t.thumbPath, t.thumbW, t.thumbH)
                if !missing.isEmpty then
                  thumbBatchInFlight.set true
                  let batch := missing.toList
                  let _ ← IO.asTask (prio := .dedicated) do
                    try
                      let mut loaded : Array (String × RasterImage) := #[]
                      for (path, w, h) in batch do
                        if let some img ← readRgbaFile path w h then
                          loaded := loaded.push (path, img)
                      if !loaded.isEmpty then
                        bankRef.modify fun b => b.putThumbsBatch loaded
                        pushUpdate qRef notify .thumbsLoaded
                    finally
                      thumbBatchInFlight.set false
          model := { model with lastScrollYSub := model.ui.scrollYSub }
          if !model.pendingCmds.isEmpty then
            for c in model.pendingCmds do
              spawnCommand c qRef bankRef notify
            model := { model with pendingCmds := [] }
          let ups ← qRef.modifyGet (fun arr => (arr, #[]))
          let nextUi := if ups.isEmpty then model.ui else ups.foldl applyUpdate model.ui
          if !ups.isEmpty then dmg := some rt.viewportDeviceRect
          let nextStore ← bankRef.modifyGet fun b =>
            let (store, b') := b.takeImageStore (activeViewerImageKey nextUi)
            (store, b')
          return ({ model with ui := nextUi, currentImages := nextStore }, dmg))
        (fun _ => true)
        (fun _ _ _ => none)
        (some wakeFd)
        (fun m => !m.pendingCmds.isEmpty)
        (animationVisible := fun rt =>
          let m := rt.app
          let st := m.ui
          let gDrag := rt.activeScrollbarDrag.any (·.regionId == Ui.idGridScroll)
          let sDrag := rt.activeScrollbarDrag.any (·.regionId == sidebarScrollId)
          let spinVis := (st.camera.busy || st.b2SyncBusy) && rt.windowFocused && st.sidebarOpen && st.viewerTileId.isNone
          let gSb := if m.gridLimitSub > 0 then st.gridScrollbar else {}
          let sSb := if m.sidebarLimitSub > 0 then st.sidebarScrollbar else {}
          needsFrameFromShell st.gridScroll gSb st.nowMs gDrag false spinVis false false false ||
          needsFrameFromShell st.sidebarScroll sSb st.nowMs sDrag false false false false false)
        (animationPeriodMs := fun rt =>
          let m := rt.app
          let st := m.ui
          if st.gridScroll.coasting || st.sidebarScroll.coasting then 8
          else if st.gridScrollbar.needsAnimationTick (m.gridLimitSub > 0) st.nowMs false ||
                  st.sidebarScrollbar.needsAnimationTick (m.sidebarLimitSub > 0) st.nowMs false then 16
          else 83)
        (focusTraps := fun m =>
          if m.ui.kitContextMenu.isSome then [[]]
          else if m.ui.kitPalette.isOpen then
            [paletteCardHitId :: (List.range 100).map (paletteRowHitBase + ·)]
          else [])
        (images := fun m => m.currentImages)
        (cursorShape := fun rt =>
          if rt.app.ui.viewerTileId.isNone && rt.app.ui.sidebarOpen then
            let sh := { rt.app.ui.shellLayout with sidebarVisible := rt.app.ui.sidebarOpen }
            sh.cursorOverride rt.app.lastPointerX
          else none)
    closeExtraFonts extraFonts
    Runtime.shutdownRuntime rt
    return 0
  catch e =>
    IO.eprintln s!"fuji-bridge-desktop: cannot open Wayland window: {e}"
    return 1

end FujiDesktop

def main := FujiDesktop.main
