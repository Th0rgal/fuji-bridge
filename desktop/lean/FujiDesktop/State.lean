import FujiDesktop.Theme
import LeanUI.Kit.Selection
import LeanUI.Kit.AppShell
import LeanUI.Kit.ContextMenu
import LeanUI.Kit.CommandPalette
/-!
# FujiDesktop.State — Pure Lean 4 application state & `LeanUI.Kit.SelectionState` reducer (`0` FFI)
-/
namespace FujiDesktop

inductive AppPage where
  | photos
  | recipes
  | backup
  | diagnostics
  deriving DecidableEq, Repr, Inhabited

inductive GalleryTab where
  | camera
  | imported
  deriving DecidableEq, Repr, Inhabited

inductive ImportFormat where
  | jpgOnly
  | jpgAndRaw
  | rawOnly
  deriving DecidableEq, Repr, Inhabited

def ImportFormat.label : ImportFormat → String
  | .jpgOnly => "JPEG"
  | .jpgAndRaw => "JPEG + RAF"
  | .rawOnly => "RAF Only"

def ImportFormat.cycle : ImportFormat → ImportFormat
  | .jpgAndRaw => .jpgOnly
  | .jpgOnly => .rawOnly
  | .rawOnly => .jpgAndRaw

def ImportFormat.toCliArg : ImportFormat → String
  | .jpgOnly => "jpg"
  | .jpgAndRaw => "jpg-raw"
  | .rawOnly => "raw"

def ImportFormat.fromCliArg : String → ImportFormat
  | "jpg" => .jpgOnly
  | "raw" => .rawOnly
  | _ => .jpgAndRaw

inductive LibraryFilter where
  | all
  | rawOnly
  | unarchivedB2
  deriving DecidableEq, Repr, Inhabited

inductive LinkKind where
  | none
  | usb
  | ble
  | wifi
  deriving DecidableEq, Repr, Inhabited

structure PhotoTile where
  id : Nat
  stem : String
  widthPx : Nat
  heightPx : Nat
  hasJpeg : Bool
  hasRaw : Bool
  archivedB2 : Bool
  rawOffloaded : Bool := false
  rawB2Name : String := ""
  recipeFilm : String := ""
  recipeText : String := ""
  exifText : String := ""
  filePath : String := ""
  rawPath : String := ""
  thumbPath : String := ""
  thumbW : Nat := 0
  thumbH : Nat := 0
  texId : Option Nat := none
  sizeBytes : Nat := 0
  captured : String := ""
  handle : Nat := 0
  liked : Bool := false
  deriving DecidableEq, Repr, Inhabited

def PhotoTile.badge (t : PhotoTile) : String :=
  if t.hasJpeg && t.hasRaw then "J+R"
  else if t.hasJpeg && t.rawOffloaded then "J+☁R"
  else if t.hasRaw then "RAW"
  else if t.rawOffloaded then "☁R"
  else ""

structure RecipeGroup where
  film : String
  signature : String
  count : Nat
  sampleStem : String
  thumbPath : String := ""
  thumbW : Nat := 0
  thumbH : Nat := 0
  texId : Option Nat := none
  deriving DecidableEq, Repr, Inhabited

structure BackupEntry where
  name : String
  sizeBytes : Nat
  path : String
  deriving DecidableEq, Repr, Inhabited

structure CameraCardState where
  cameraName : String := "No camera"
  link : LinkKind := .none
  batteryPct : Option Nat := none
  busy : Bool := false
  phase : String := "Idle"
  speedMbpsX10 : Nat := 0
  doneCount : Nat := 0
  totalCount : Nat := 0
  deriving DecidableEq, Repr, Inhabited

structure FujiState where
  theme : ThemeMode := .dark
  page : AppPage := .photos
  tab : GalleryTab := .imported
  format : ImportFormat := .jpgAndRaw
  filter : LibraryFilter := .all
  sidebarOpen : Bool := true
  shellLayout : LeanUI.Kit.AppShell.ShellLayoutState := {}
  selection : LeanUI.Kit.SelectionState Nat := {}
  kitContextMenu : Option LeanUI.Kit.ContextMenu.ContextMenuState := none
  kitPalette : LeanUI.Kit.CommandPalette.PaletteState :=
    { placeholder := "Search camera commands, Fujifilm recipes, or shots…" }
  paletteOpen : Bool := false
  paletteQuery : String := ""
  viewerTileId : Option Nat := none
  inspectorOpen : Bool := true
  rowHeightPx : Nat := 190
  camera : CameraCardState := {}
  cameraTiles : List PhotoTile := []
  importedTiles : List PhotoTile := []
  selectedIds : List Nat := []
  lastSelectedId : Option Nat := none
  modsHeld : UInt32 := 0
  previewRunning : Bool := false
  likedStems : List String := []
  daemonOnline : Bool := false
  photosDir : String := ""
  b2Remote : String := ""
  archivedCount : Nat := 0
  totalFiles : Nat := 0
  autoSyncEnabled : Bool := true
  b2SyncBusy : Bool := false
  b2Done : Nat := 0
  b2Total : Nat := 0
  b2SpeedMbpsX10 : Nat := 0
  b2LastError : String := ""
  offloadedRafsCount : Nat := 0
  offloadableRafBytes : Nat := 0
  usbCameraName : String := ""
  bleCameraName : String := ""
  bleCameraAddr : String := ""
  statusMessage : String := "Starting Fuji Bridge…"
  recipes : List RecipeGroup := []
  backups : List BackupEntry := []
  diagLines : List String := []
  scrollYSub : Nat := 0
  gridScroll : LeanUI.Kit.AppShell.ScrollPhysics :=
    { touchpadGainNum := 230, wheelGainNum := 380 }
  sidebarScroll : LeanUI.Kit.AppShell.ScrollPhysics := {}
  gridScrollbar : LeanUI.Kit.AppShell.OverlayScrollbarState := {}
  sidebarScrollbar : LeanUI.Kit.AppShell.OverlayScrollbarState := {}
  nowMs : Nat := 0
  viewerTexId : Option Nat := none
  viewerTexKey : String := ""
  viewerRecipeRows : List (String × String) := []
  viewerExifRows : List (String × String) := []
  deriving Repr, Inhabited

def minRowHeightPx : Nat := 80
def maxRowHeightPx : Nat := 420

@[inline] def clampRowHeight (h : Nat) : Nat :=
  if h < minRowHeightPx then minRowHeightPx
  else if h > maxRowHeightPx then maxRowHeightPx
  else h

def toggleStem (stems : List String) (stem : String) : List String :=
  let key := stem.toUpper
  if stems.contains key then stems.filter (· != key) else key :: stems

def isTileLiked (s : FujiState) (t : PhotoTile) : Bool :=
  t.liked || s.likedStems.contains t.stem.toUpper

def filterTiles (flt : LibraryFilter) (tiles : List PhotoTile) : List PhotoTile :=
  match flt with
  | .all => tiles
  | .rawOnly => tiles.filter (·.hasRaw)
  | .unarchivedB2 => tiles.filter (fun t => !t.archivedB2)

def activeTiles (s : FujiState) : List PhotoTile :=
  let base := match s.tab with
    | .camera => s.cameraTiles
    | .imported => s.importedTiles
  filterTiles s.filter base

inductive UiEvent where
  | switchPage (p : AppPage)
  | switchTab (t : GalleryTab)
  | setFormat (f : ImportFormat)
  | setFilter (f : LibraryFilter)
  | toggleTheme
  | toggleSidebar
  | openPalette
  | setPaletteQuery (q : String)
  | plainSelect (id : Nat)
  | toggleSelect (id : Nat)
  | rangeSelect (targetId : Nat)
  | contextSelect (id : Nat)
  | selectAllActive
  | clearSelection
  | toggleLike (stem : String)
  | openViewer (id : Nat)
  | stepViewer (delta : Int)
  | toggleInspector
  | toggleAutoSync
  | zoomBy (delta : Int)
  | escape
  deriving DecidableEq, Repr

def syncSelectionFields (s : FujiState) (sel : LeanUI.Kit.SelectionState Nat) : FujiState :=
  { s with
    selection := sel
    selectedIds := sel.selected
    lastSelectedId := sel.anchor.orElse (fun _ => sel.primary) }

/-- Zero the grid offset and coasting while keeping the configured touchpad/wheel gain. -/
def resetGridScroll (sp : LeanUI.Kit.AppShell.ScrollPhysics) : LeanUI.Kit.AppShell.ScrollPhysics :=
  { sp with
    offsetPx := 0
    limitPx := 0
    remSub := 0
    velPxPerMs := 0.0
    prevVelPxPerMs := 0.0
    prevFlickMs := 0
    lastEventMs := 0
    coasting := false
    brakeCaptured := false }

def reduce (s : FujiState) (ev : UiEvent) : FujiState :=
  match ev with
  | .switchPage p =>
    { s with page := p, paletteOpen := false, kitPalette := s.kitPalette.close, kitContextMenu := none,
             scrollYSub := 0, gridScroll := resetGridScroll s.gridScroll }
  | .switchTab t =>
    syncSelectionFields { s with tab := t, kitContextMenu := none, scrollYSub := 0, gridScroll := resetGridScroll s.gridScroll } {}
  | .setFormat f => { s with format := f }
  | .setFilter f => { s with filter := f, scrollYSub := 0, gridScroll := resetGridScroll s.gridScroll }
  | .toggleTheme =>
    { s with theme := s.theme.toggle }
  | .toggleSidebar => { s with sidebarOpen := !s.sidebarOpen }
  | .openPalette =>
    { s with paletteOpen := true, paletteQuery := "", kitPalette := s.kitPalette.openFresh }
  | .setPaletteQuery q =>
    { s with paletteQuery := q, kitPalette := { s.kitPalette with query := q, selectedIdx := 0 } }
  | .plainSelect id =>
    syncSelectionFields s (s.selection.plainClick id)
  | .toggleSelect id =>
    syncSelectionFields s (s.selection.toggleClick id)
  | .rangeSelect targetId =>
    let order := (activeTiles s).map (·.id)
    syncSelectionFields s (s.selection.shiftClick order targetId)
  | .contextSelect id =>
    syncSelectionFields s (s.selection.contextClick id)
  | .selectAllActive =>
    let ids := (activeTiles s).map (·.id)
    syncSelectionFields s { selected := ids, primary := ids.head?, anchor := ids.head? }
  | .clearSelection =>
    syncSelectionFields s {}
  | .toggleLike stem =>
    let key := stem.toUpper
    let nextStems := toggleStem s.likedStems key
    let nextLiked := nextStems.contains key
    let upd (ts : List PhotoTile) :=
      ts.map fun t => if t.stem.toUpper == key then { t with liked := nextLiked } else t
    { s with
      likedStems := nextStems
      importedTiles := upd s.importedTiles
      cameraTiles := upd s.cameraTiles }
  | .openViewer id =>
    { s with viewerTileId := some id, paletteOpen := false, kitPalette := s.kitPalette.close, kitContextMenu := none, viewerTexId := none, viewerTexKey := "" }
  | .stepViewer delta =>
    match s.viewerTileId with
    | none => s
    | some cur =>
      let tiles := activeTiles s
      let rec idxOf (xs : List PhotoTile) (i : Nat) : Option Nat :=
        match xs with
        | [] => none
        | x :: rest => if x.id == cur then some i else idxOf rest (i + 1)
      match idxOf tiles 0 with
      | none => s
      | some idx =>
        if tiles.isEmpty then s
        else
          let n := tiles.length
          let nextIdx :=
            if delta < 0 then
              if idx == 0 then n - 1 else idx - 1
            else
              (idx + 1) % n
          match tiles[nextIdx]? with
          | some next => { s with viewerTileId := some next.id, viewerTexId := none, viewerTexKey := "" }
          | none => s
  | .toggleInspector => { s with inspectorOpen := !s.inspectorOpen }
  | .toggleAutoSync => { s with autoSyncEnabled := !s.autoSyncEnabled }
  | .zoomBy delta =>
    let next : Int := Int.ofNat s.rowHeightPx + delta
    let clampedNat : Nat := if next < 0 then 0 else next.toNat
    { s with rowHeightPx := clampRowHeight clampedNat }
  | .escape =>
    if s.kitContextMenu.isSome then { s with kitContextMenu := none }
    else if s.paletteOpen || s.kitPalette.isOpen then
      { s with paletteOpen := false, paletteQuery := "", kitPalette := s.kitPalette.close }
    else if s.viewerTileId.isSome then
      { s with viewerTileId := none, viewerTexId := none, viewerTexKey := "" }
    else syncSelectionFields s {}

end FujiDesktop
