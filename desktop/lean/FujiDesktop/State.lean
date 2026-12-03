import FujiDesktop.Theme
/-!
# FujiDesktop.State — Pure Lean 4 application state & event reducer (`0` FFI)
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
  else if t.hasRaw then "RAW"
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
  -- Live daemon & hardware telemetry
  daemonOnline : Bool := false
  photosDir : String := ""
  b2Remote : String := ""
  archivedCount : Nat := 0
  totalFiles : Nat := 0
  usbCameraName : String := ""
  bleCameraName : String := ""
  bleCameraAddr : String := ""
  statusMessage : String := "Starting Fuji Bridge..."
  recipes : List RecipeGroup := []
  backups : List BackupEntry := []
  diagLines : List String := []
  scrollYSub : Nat := 0
  viewerTexId : Option Nat := none
  viewerRecipeRows : List (String × String) := []
  viewerExifRows : List (String × String) := []
  deriving DecidableEq, Repr, Inhabited

def minRowHeightPx : Nat := 80
def maxRowHeightPx : Nat := 420

@[inline] def clampRowHeight (h : Nat) : Nat :=
  if h < minRowHeightPx then minRowHeightPx
  else if h > maxRowHeightPx then maxRowHeightPx
  else h

def toggleId (ids : List Nat) (target : Nat) : List Nat :=
  if ids.contains target then
    ids.filter (· != target)
  else
    target :: ids

def toggleStem (stems : List String) (stem : String) : List String :=
  let key := stem.toUpper
  if stems.contains key then
    stems.filter (· != key)
  else
    key :: stems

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
  | toggleSelect (id : Nat)
  | rangeSelect (targetId : Nat)
  | selectAllActive
  | clearSelection
  | toggleLike (stem : String)
  | openViewer (id : Nat)
  | stepViewer (delta : Int)
  | toggleInspector
  | zoomBy (delta : Int)
  | escape
  deriving DecidableEq, Repr

def reduce (s : FujiState) (ev : UiEvent) : FujiState :=
  match ev with
  | .switchPage p => { s with page := p, paletteOpen := false, scrollYSub := 0 }
  | .switchTab t => { s with tab := t, selectedIds := [], scrollYSub := 0 }
  | .setFormat f => { s with format := f }
  | .setFilter f => { s with filter := f, scrollYSub := 0 }
  | .toggleTheme =>
    { s with theme := match s.theme with | .dark => .light | .light => .dark }
  | .toggleSidebar => { s with sidebarOpen := !s.sidebarOpen }
  | .openPalette => { s with paletteOpen := true, paletteQuery := "" }
  | .setPaletteQuery q => { s with paletteQuery := q }
  | .toggleSelect id =>
    { s with selectedIds := toggleId s.selectedIds id, lastSelectedId := some id }
  | .rangeSelect targetId =>
    let tiles := activeTiles s
    let rec idxOfRange (xs : List PhotoTile) (i : Nat) (k : Nat) : Option Nat :=
      match xs with
      | [] => none
      | x :: rest => if x.id == k then some i else idxOfRange rest (i + 1) k
    match s.lastSelectedId.bind (idxOfRange tiles 0), idxOfRange tiles 0 targetId with
    | some a, some b =>
      let lo := min a b
      let hi := max a b
      let slice := (tiles.drop lo).take (hi - lo + 1)
      let merged := slice.foldl (fun acc t => if acc.contains t.id then acc else t.id :: acc) s.selectedIds
      { s with selectedIds := merged, lastSelectedId := some targetId }
    | _, _ =>
      { s with selectedIds := toggleId s.selectedIds targetId, lastSelectedId := some targetId }
  | .selectAllActive =>
    let ids := (activeTiles s).map (·.id)
    { s with selectedIds := ids, lastSelectedId := ids.head? }
  | .clearSelection => { s with selectedIds := [], lastSelectedId := none }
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
  | .openViewer id => { s with viewerTileId := some id, paletteOpen := false, viewerTexId := none }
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
          | some next => { s with viewerTileId := some next.id, viewerTexId := none }
          | none => s
  | .toggleInspector => { s with inspectorOpen := !s.inspectorOpen }
  | .zoomBy delta =>
    let next : Int := Int.ofNat s.rowHeightPx + delta
    let clampedNat : Nat := if next < 0 then 0 else next.toNat
    { s with rowHeightPx := clampRowHeight clampedNat }
  | .escape =>
    if s.paletteOpen then { s with paletteOpen := false, paletteQuery := "" }
    else if s.viewerTileId.isSome then { s with viewerTileId := none, viewerTexId := none }
    else { s with selectedIds := [] }

end FujiDesktop
