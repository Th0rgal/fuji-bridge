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
  deriving DecidableEq, Repr, Inhabited

def PhotoTile.badge (t : PhotoTile) : String :=
  if t.hasJpeg && t.hasRaw then "J+R"
  else if t.hasRaw then "RAW"
  else ""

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
  tab : GalleryTab := .camera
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

def filterTiles (flt : LibraryFilter) (tiles : List PhotoTile) : List PhotoTile :=
  match flt with
  | .all => tiles
  | .rawOnly => tiles.filter (·.hasRaw)
  | .unarchivedB2 => tiles.filter (fun t => !t.archivedB2)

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
  | clearSelection
  | openViewer (id : Nat)
  | toggleInspector
  | zoomBy (delta : Int)
  | escape
  deriving DecidableEq, Repr

def reduce (s : FujiState) (ev : UiEvent) : FujiState :=
  match ev with
  | .switchPage p => { s with page := p, paletteOpen := false }
  | .switchTab t => { s with tab := t, selectedIds := [] }
  | .setFormat f => { s with format := f }
  | .setFilter f => { s with filter := f }
  | .toggleTheme =>
    { s with theme := match s.theme with | .dark => .light | .light => .dark }
  | .toggleSidebar => { s with sidebarOpen := !s.sidebarOpen }
  | .openPalette => { s with paletteOpen := true, paletteQuery := "" }
  | .setPaletteQuery q => { s with paletteQuery := q }
  | .toggleSelect id => { s with selectedIds := toggleId s.selectedIds id }
  | .clearSelection => { s with selectedIds := [] }
  | .openViewer id => { s with viewerTileId := some id, paletteOpen := false }
  | .toggleInspector => { s with inspectorOpen := !s.inspectorOpen }
  | .zoomBy delta =>
    let next : Int := Int.ofNat s.rowHeightPx + delta
    let clampedNat : Nat := if next < 0 then 0 else next.toNat
    { s with rowHeightPx := clampRowHeight clampedNat }
  | .escape =>
    if s.paletteOpen then { s with paletteOpen := false, paletteQuery := "" }
    else if s.viewerTileId.isSome then { s with viewerTileId := none }
    else { s with selectedIds := [] }

end FujiDesktop
