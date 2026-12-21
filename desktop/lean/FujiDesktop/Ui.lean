import LeanUI.Defs
import LeanUI.Kernel
import LeanUI.Text
import LeanUI.Runtime
import LeanUI.Kit
import LeanUI.Kit.Shaper
import Std.Data.HashMap
import FujiDesktop.Theme
import FujiDesktop.State
import FujiDesktop.GridLayout
/-!
# FujiDesktop.Ui — `LeanUI.Kit.AppShell` + Slot-0 `TwoTierImageBank` + Multi-Select Camera Importer

Migrated onto `Th0rgal/lean-ui` (`LeanUI.Kit` + `LeanUI.Kit.Media` + `LeanUI.Kit.Selection`):
- Resizable `220px` (`160..420px`, `±4px` divider grab & double-click reset) frosted sidebar (`78%`
  `#121313` `0xC7` Dark / `86%` `#F6F6F4` `0xDB` Light), `35px` aligned topbar, uniform `30px`/`9px`
  `SidebarTree` rows, and live 60-step spinner during USB-C / BLE→Wi-Fi camera card scans & transfers.
- Canonical `Michelangelus` editorial serif headers + `Lilex` (`tnum`) camera telemetry & speed badges.
- HarfBuzz-measured pill & button centering (`LeanUI.Kit.Toolbar` + `Text.layoutTextRun`, zero `len * 56 / 100`).
- `LeanUI.Kit.SelectionState Nat` multi-selection highlights (`Shift-click` range, `Cmd/Ctrl-click` toggle)
  + theme-adaptive 2-level `LeanUI.Kit.ContextMenu` and `560px` `CommandPalette`.
-/
namespace FujiDesktop.Ui

open LeanUI
open LeanUI.Kit
open LeanUI.Kit.Theme
open LeanUI.Kit.Icons
open LeanUI.Kit.SidebarTree
open LeanUI.Kit.Toolbar
open LeanUI.Kit.ContextMenu
open LeanUI.Kit.CommandPalette
open LeanUI.Kit.Media
open LeanUI.Kit.AppShell
open LeanUI.Kit.Shaper

-- Stable EntityIds for interactive controls
def idTabCamera : EntityId := 10
def idTabImported : EntityId := 11
def idFilterAll : EntityId := 12
def idFilterRaw : EntityId := 13
def idFilterUnarch : EntityId := 14
def idFmtJpg : EntityId := 15
def idFmtJpgRaw : EntityId := 16
def idFmtRaw : EntityId := 17
def idBtnScanUsb : EntityId := 20
def idBtnImport : EntityId := 21
def idBtnBleWifi : EntityId := 22
def idBtnStop : EntityId := 23
def idBtnArchiveB2 : EntityId := 24
def idBtnTheme : EntityId := 25
def idBtnZoomOut : EntityId := 26
def idBtnZoomIn : EntityId := 27
def idBtnRefresh : EntityId := 28
def idBtnPalette : EntityId := 29
def idNavPhotos : EntityId := 30
def idNavRecipes : EntityId := 31
def idNavBackup : EntityId := 32
def idNavDiagnostics : EntityId := 33
def idBtnBackupRun : EntityId := 34
def idBtnCompareRun : EntityId := 35
def idBtnSpeedTest : EntityId := 36
def idBtnFocus : EntityId := 37
def idBtnAutoSync : EntityId := 38
def idBtnOffloadRafs : EntityId := 39
def idBtnCycleFmt : EntityId := 47
def idBtnOpenFolio : EntityId := 48
def idBatchStar : EntityId := 49
def idViewerClose : EntityId := 40
def idViewerPrev : EntityId := 41
def idViewerNext : EntityId := 42
def idViewerInspector : EntityId := 43
def idViewerLike : EntityId := 44
def idViewerOpenFolder : EntityId := 45
def idViewerFetchRaf : EntityId := 46
def idViewerOpenFolio : EntityId := 51
def idGridScroll : EntityId := 50
def idTileBase : EntityId := 10000

structure ExtraFonts where
  serif : Text.FontHandle
  deriving Inhabited

def kitFontsOf {σ : Type} (rt : Runtime.RuntimeState σ) (extra : ExtraFonts) : KitFontBank :=
  { sans := rt.primaryFont
    sansMedium := rt.mediumFont
    sansSemibold := rt.semiboldFont
    sansBold := rt.boldFont
    serif := extra.serif
    mono := rt.monoFont }

def formatBytes (n : Nat) : String :=
  if n >= 1048576 then
    let tenths := (n * 10) / 1048576
    s!"{tenths / 10}.{tenths % 10} MB"
  else if n >= 1024 then
    s!"{n / 1024} KB"
  else
    s!"{n} B"

def truncateStr (s : String) (maxChars : Nat) : String :=
  if s.length <= maxChars then s
  else if maxChars <= 1 then "…"
  else (s.take (maxChars - 1)).toString ++ "…"

/-- Build `LeanUI.Kit.CommandPalette` catalog for Fuji Bridge v2. -/
def buildPaletteCatalog (st : FujiState) : Array PaletteItem := Id.run do
  let selCount := st.selection.count
  let impTitle :=
    if selCount > 0 then s!"Import {selCount} Selected ({st.format.label})"
    else s!"Import All Camera Shots ({st.format.label})"
  let mut items : Array PaletteItem := #[
    { id := "cmd:scanUsb", title := "Scan Camera Card (USB-C PTP)", subtitle := "Stream instant thumbnails from Fujifilm X-series", icon := "usb", shortcut := "S" },
    { id := "cmd:import", title := impTitle, subtitle := "Transfer RAW/JPEG over USB-C or Wi-Fi", icon := "download", shortcut := "I" },
    { id := "cmd:bleWifi", title := "Wake Camera via BLE → Wi-Fi", subtitle := "Wireless PTP transfer from X100VI / X-T5", icon := "wifi", shortcut := "W" },
    { id := "tab:camera", title := "Switch Tab: Camera Card", subtitle := s!"{st.cameraTiles.length} card frames", icon := "camera", shortcut := "1" },
    { id := "tab:imported", title := "Switch Tab: Local Library", subtitle := s!"{st.importedTiles.length} imported shots", icon := "grid", shortcut := "2" },
    { id := "cmd:selectAll", title := "Select All Visible Shots", subtitle := "Batch RAW/JPEG import or B2 archive", icon := "check", shortcut := "⌘A" },
    { id := "cmd:theme", title := "Toggle Dark / Light Appearance", subtitle := "Syncs live with XDG Desktop Portal", icon := if st.theme.isDark then "sun" else "moon", shortcut := "T" },
    { id := "page:recipes", title := "Open Fujifilm MakerNote Recipes", subtitle := s!"{st.recipes.length} film simulation recipes", icon := "film", shortcut := "R" },
    { id := "page:backup", title := "Open BLE Camera Settings Backup", subtitle := "~33 KB camera & custom Q-menu snapshot", icon := "cloud", shortcut := "B" },
    { id := "page:diag", title := "Open Hardware & PTP Diagnostics", subtitle := "USB speed benchmark & VirtualBody compare", icon := "sliders", shortcut := "D" },
    { id := "cmd:b2", title := "Sync Library to Backblaze B2 & Folio", subtitle := "Upload new JPEG/RAF + SHA256SUMS and index in Folio", icon := "upload", shortcut := "A" },
    { id := "cmd:b2Dry", title := "Verify Backblaze B2 Archive (Dry Run)", subtitle := "Check pending B2 uploads without transferring", icon := "cloud", shortcut := "" },
    { id := "cmd:offloadRafs", title := "Free Local RAFs (verified in B2)", subtitle := if st.offloadableRafBytes > 0 then s!"Reclaim {formatBytes st.offloadableRafBytes} (keeps JPEGs & Folio)" else "Verify B2 SHA-256 before freeing local .RAF files", icon := "trash", shortcut := "" },
    { id := "cmd:toggleAutoSync", title := s!"Auto-Sync B2 & Folio: {if st.autoSyncEnabled then "Turn Off" else "Turn On"}", subtitle := "Automatically sync imported shots to Folio & Backblaze B2", icon := "sync", shortcut := "" },
    { id := "cmd:openFolio", title := "Open in Folio Photos", subtitle := "View Fuji shots in Folio Photos Desktop", icon := "photo", shortcut := "" },
    { id := "cmd:refresh", title := "Refresh Library & Camera Status", subtitle := "Re-probe USB-C & BLE cameras", icon := "refresh", shortcut := "F5" }
  ]
  for t in (activeTiles st).take 8 do
    items := items.push {
      id := s!"open:{t.id}"
      title := t.stem
      subtitle := s!"{if t.recipeFilm.isEmpty then "Fujifilm" else t.recipeFilm} · {if t.hasRaw && t.hasJpeg then "JPEG + RAF" else if t.hasRaw then "RAF" else "JPEG"}"
      icon := "photo"
    }
  return items

/-- Build theme-adaptive 2-level `LeanUI.Kit.ContextMenu` for batch RAW/JPEG camera import & library actions. -/
def buildFujiContextMenu (st : FujiState) (x y : Int) : ContextMenuState :=
  let count := max 1 st.selection.count
  let suffix := if count > 1 then s!" ({count})" else ""
  let selTile? :=
    st.selection.primary.orElse (fun _ => st.selection.selected.head?)
      |>.bind (fun tid => (activeTiles st).find? (·.id == tid))
  let fmtSub : Array MenuItem := #[
    MenuItem.action "fmt:jpg" "JPEG Only" "photo" "" (checked := st.format == .jpgOnly),
    MenuItem.action "fmt:both" "JPEG + RAF" "film" "" (checked := st.format == .jpgAndRaw),
    MenuItem.action "fmt:raw" "RAF Only" "film" "" (checked := st.format == .rawOnly)
  ]
  let rafItems : Array MenuItem :=
    if selTile?.any (·.rawOffloaded) then
      #[MenuItem.action "ctx:fetchRaf" "Download RAF from B2" "download" ""]
    else if selTile?.any (fun t => t.hasRaw && t.archivedB2) then
      #[MenuItem.action "ctx:offloadRaf" ("Free Local RAF" ++ suffix ++ " (in B2)") "cloud" ""]
    else #[]
  { x := x
    y := y
    items := #[
      MenuItem.action "ctx:import" (s!"Import{suffix} ({st.format.label})") "download" "I",
      MenuItem.folderSubmenu "ctx:fmt" "Import Format" fmtSub "sliders",
      MenuItem.separator,
      MenuItem.action "ctx:open" "Open Preview" "expand" "↵",
      MenuItem.action "ctx:openFolio" "Open in Folio Photos" "photo" "",
      MenuItem.action "ctx:openFolder" "Open in File Explorer" "folder-open" "O",
      MenuItem.action "ctx:like" ("Star" ++ suffix ++ " in Folio") "heart" "F",
      MenuItem.separator,
      MenuItem.action "ctx:b2" "Sync to B2 & Folio" "upload" "A"
    ] ++ rafItems ++ #[
      MenuItem.separator,
      MenuItem.action "ctx:scanUsb" "Rescan USB-C Card" "usb" "S",
      MenuItem.action "ctx:bleWifi" "BLE → Wi-Fi Wake" "wifi" "W"
    ] }

-- =============================================================================
-- Scene Builder Helpers (for custom grid tiles, recipe cards & `#0B0B0C` Lightbox)
-- =============================================================================

private structure Builder where
  sc : Nat
  ac : Text.GlyphAtlasCache
  prims : Scene := #[]
  hits : Array (EntityId × Rect) := #[]
  focus : Array EntityId := #[]

private def px (sc : Nat) (n : Int) : Int := (n * (sc : Int)) / (scaleDen : Int)
private def pxN (sc : Nat) (n : Nat) : Nat := (n * sc) / scaleDen
private def sub (n : Int) : Int := n * (subPerPx : Int)
private def pxSub (sc : Nat) (nSub : Int) : Int := (nSub * (sc : Int)) / ((subPerPx * scaleDen : Nat) : Int)

private def devRect (sc : Nat) (x y w h : Int) : Rect :=
  { x := px sc x, y := px sc y, w := px sc w, h := px sc h }

private def devRectSub (sc : Nat) (xSub ySub wSub hSub : Int) : Rect :=
  let x0 := pxSub sc xSub
  let y0 := pxSub sc ySub
  let x1 := pxSub sc (xSub + wSub)
  let y1 := pxSub sc (ySub + hSub)
  { x := x0, y := y0, w := max 1 (x1 - x0), h := max 1 (y1 - y0) }

private def subRect (x y w h : Int) : Rect :=
  { x := sub x, y := sub y, w := sub w, h := sub h }

private def pushQuad (b : Builder) (x y w h : Int) (fill : Color) (rad : Nat := 0)
    (bw : Nat := 0) (border : Color := 0) : Builder :=
  let bwPx := if bw > 0 then max 1 (pxN b.sc bw) else 0
  { b with prims := b.prims.push (.quad (devRect b.sc x y w h) fill (pxN b.sc rad) bwPx border) }

private def pushQuadSub (b : Builder) (xSub ySub wSub hSub : Int) (fill : Color) (rad : Nat := 0)
    (bw : Nat := 0) (border : Color := 0) : Builder :=
  let bwPx := if bw > 0 then max 1 (pxN b.sc bw) else 0
  { b with prims := b.prims.push (.quad (devRectSub b.sc xSub ySub wSub hSub) fill (pxN b.sc rad) bwPx border) }

private def pushRRect (b : Builder) (x y w h : Int) (fill : Color)
    (bt br bb bl : Nat) (border : Color) : Builder :=
  let s (v : Nat) := if v > 0 then max 1 (pxN b.sc v) else 0
  { b with prims := b.prims.push (.rrect (devRect b.sc x y w h) fill (0, 0, 0, 0) (s bt, s br, s bb, s bl) border) }

private def pushHit (b : Builder) (id : EntityId) (x y w h : Int) : Builder :=
  { b with hits := b.hits.push (id, subRect x y w h), focus := b.focus.push id }

private def pushHitSub (b : Builder) (id : EntityId) (xSub ySub wSub hSub : Int) : Builder :=
  { b with hits := b.hits.push (id, { x := xSub, y := ySub, w := wSub, h := hSub }), focus := b.focus.push id }

private def drawText (b : Builder) (font : Text.FontHandle) (pt : Nat)
    (x y : Int) (col : Color) (txt : String) (features : String := "") : IO Builder := do
  if txt.isEmpty || font.facePtr == 0 then return b
  let (ac', _, glyphs) ← Text.layoutTextRun b.ac font (pt * subPerPx) b.sc (sub x) (sub y) col txt features
  return { b with ac := ac', prims := b.prims ++ glyphs }

private def drawTextSub (b : Builder) (font : Text.FontHandle) (pt : Nat)
    (xSub ySub : Int) (col : Color) (txt : String) (features : String := "") : IO Builder := do
  if txt.isEmpty || font.facePtr == 0 then return b
  let (ac', _, glyphs) ← Text.layoutTextRun b.ac font (pt * subPerPx) b.sc xSub ySub col txt features
  return { b with ac := ac', prims := b.prims ++ glyphs }

private def drawTextAdv (b : Builder) (font : Text.FontHandle) (pt : Nat)
    (x y : Int) (col : Color) (txt : String) (features : String := "") : IO (Builder × Int) := do
  if txt.isEmpty || font.facePtr == 0 then return (b, 0)
  let (ac', advSub, glyphs) ← Text.layoutTextRun b.ac font (pt * subPerPx) b.sc (sub x) (sub y) col txt features
  return ({ b with ac := ac', prims := b.prims ++ glyphs }, advSub / (subPerPx : Int))

/-- Exact HarfBuzz-measured horizontal text centering (zero `len * 56 / 100` heuristics!). -/
private def drawCenteredText (b : Builder) (font : Text.FontHandle) (pt : Nat)
    (x y w h : Int) (col : Color) (txt : String) (features : String := "") : IO Builder := do
  if txt.isEmpty || font.facePtr == 0 then return b
  let (ac1, advSub, _) ← Text.layoutTextRun b.ac font (pt * subPerPx) b.sc 0 0 col txt features
  let txSub := sub x + max (sub 8) ((sub w - advSub) / 2)
  let tySub := sub y + (sub h) / 2 + sub (pt / 3 + 1)
  let (ac2, _, glyphs) ← Text.layoutTextRun ac1 font (pt * subPerPx) b.sc txSub tySub col txt features
  return { b with ac := ac2, prims := b.prims ++ glyphs }

private def drawCenteredTextSub (b : Builder) (font : Text.FontHandle) (pt : Nat)
    (xSub ySub wSub hSub : Int) (col : Color) (txt : String) (features : String := "") : IO Builder := do
  if txt.isEmpty || font.facePtr == 0 then return b
  let (ac1, advSub, _) ← Text.layoutTextRun b.ac font (pt * subPerPx) b.sc 0 0 col txt features
  let txSub := xSub + max (sub 4) ((wSub - advSub) / 2)
  let tySub := ySub + hSub / 2 + sub (pt / 3 + 1)
  let (ac2, _, glyphs) ← Text.layoutTextRun ac1 font (pt * subPerPx) b.sc txSub tySub col txt features
  return { b with ac := ac2, prims := b.prims ++ glyphs }

private def drawButton (b : Builder) (font : Text.FontHandle) (id : EntityId)
    (x y w h : Int) (label : String) (hovered : Bool)
    (fill fillHov border fg : Color) (pt : Nat := 12) (rad : Nat := 7) : IO Builder := do
  let f := if hovered then fillHov else fill
  let b1 := pushQuad b x y w h f rad (if border == 0 then 0 else 1) border
  let b2 := pushHit b1 id x y w h
  drawCenteredText b2 font pt x y w h fg label

private def drawKitIconInBox (b : Builder) (name : String) (x y w h : Int)
    (sizeLogical : Nat) (col : Color) (strokeTenths : Nat := 15) : Builder :=
  let box := devRect b.sc x y w h
  let iconPx := max 8 (pxN b.sc sizeLogical)
  let stViewbox := max 44 (min 84 (strokeTenths * 4))
  let (ac', entry) := b.ac.getOrRasterizeIcon (LeanUI.Kit.Icons.iconPaths name) iconPx iconPx stViewbox
  let ix := box.x + (box.w - (iconPx : Int)) / 2
  let iy := box.y + (box.h - (iconPx : Int)) / 2
  let dst : Rect := { x := ix, y := iy, w := iconPx, h := iconPx }
  { b with ac := ac', prims := b.prims.push (.mask entry.page entry.uv dst col) }

private def drawKitIconInBoxSub (b : Builder) (name : String) (xSub ySub wSub hSub : Int)
    (sizeLogical : Nat) (col : Color) (strokeTenths : Nat := 15) : Builder :=
  let box := devRectSub b.sc xSub ySub wSub hSub
  let iconPx := max 8 (pxN b.sc sizeLogical)
  let stViewbox := max 44 (min 84 (strokeTenths * 4))
  let (ac', entry) := b.ac.getOrRasterizeIcon (LeanUI.Kit.Icons.iconPaths name) iconPx iconPx stViewbox
  let ix := box.x + (box.w - (iconPx : Int)) / 2
  let iy := box.y + (box.h - (iconPx : Int)) / 2
  let dst : Rect := { x := ix, y := iy, w := iconPx, h := iconPx }
  { b with ac := ac', prims := b.prims.push (.mask entry.page entry.uv dst col) }

-- =============================================================================
-- `LeanUI.Kit.SidebarTree` & `LeanUI.Kit.Toolbar` Builders
-- =============================================================================

private def activeSidebarId (st : FujiState) : String :=
  match st.page with
  | .photos => if st.tab == .camera then "tab:camera" else "tab:imported"
  | .recipes => "nav:recipes"
  | .backup | .diagnostics => "nav:backup"

/-- Slim, Folio-aligned 4-item sidebar (`Camera Card`, `Local Library`, `Fuji Recipes`, `Sync & Storage`)
    plus a single unified `B2 & Folio` cloud status footer. -/
def buildFujiSidebarRows (st : FujiState) : Array SidebarRow := Id.run do
  let camTitle :=
    if !st.usbCameraName.isEmpty then truncateStr st.usbCameraName 18
    else if !st.bleCameraName.isEmpty then truncateStr st.bleCameraName 18
    else if st.camera.cameraName != "No camera" then st.camera.cameraName
    else "Camera Card"
  let camBadgeTxt :=
    if st.camera.busy && st.camera.totalCount > 0 then s!"{st.camera.doneCount}/{st.camera.totalCount}"
    else if st.cameraTiles.length > 0 then toString st.cameraTiles.length
    else ""
  let linkIcon :=
    if st.camera.link == .wifi then "wifi"
    else if st.camera.link == .usb || !st.usbCameraName.isEmpty then "usb"
    else "camera"
  let battShortcut :=
    match st.camera.batteryPct with
    | some pct => s!"{pct}%"
    | none => ""

  let unarchCount := (st.importedTiles.filter (fun t => !t.archivedB2)).length
  let syncBadgeTxt :=
    if st.b2SyncBusy && st.b2Total > 0 then s!"{st.b2Done}/{st.b2Total}"
    else if unarchCount > 0 then s!"{unarchCount}↑"
    else if st.offloadableRafBytes > 0 then formatBytes st.offloadableRafBytes
    else ""

  let mut rows : Array SidebarRow := #[
    { widgetId := idTabCamera, id := "tab:camera", kind := .nav, title := camTitle, icon := linkIcon,
      isRunning := st.camera.busy, badgeText := camBadgeTxt, shortcut := battShortcut },
    { widgetId := idTabImported, id := "tab:imported", kind := .nav, title := "Local Library", icon := "grid",
      badge := some st.importedTiles.length },
    { widgetId := idNavRecipes, id := "nav:recipes", kind := .nav, title := "Fuji Recipes", icon := "film",
      badge := if st.recipes.isEmpty then none else some st.recipes.length },
    { widgetId := idNavBackup, id := "nav:backup", kind := .nav, title := "Sync & Storage", icon := "cloud",
      isRunning := st.b2SyncBusy, badgeText := syncBadgeTxt }
  ]

  let b2Title :=
    if st.b2SyncBusy then
      if st.b2Total > 0 && st.b2SpeedMbpsX10 > 0 then
        s!"Syncing {st.b2Done}/{st.b2Total} · {st.b2SpeedMbpsX10 / 10}.{st.b2SpeedMbpsX10 % 10} MB/s"
      else if st.b2Total > 0 then s!"Syncing {st.b2Done}/{st.b2Total}…"
      else "Syncing B2 & Folio…"
    else if st.b2Remote.isEmpty then "B2 & Folio · Local"
    else if unarchCount > 0 then s!"Sync {unarchCount} to B2 & Folio"
    else s!"B2 & Folio · {st.archivedCount} synced"
  rows := rows.push {
    widgetId := idBtnArchiveB2
    id := "footer:b2"
    kind := .footer
    title := b2Title
    icon := if st.b2SyncBusy then "sync" else if unarchCount > 0 then "upload" else "cloud"
    isRunning := st.b2SyncBusy
    shortcut := "A"
  }
  return rows

private def buildFujiStageTopbar (theme : LeanUI.Theme) (st : FujiState)
    (stageW : Nat) (hovered : Option EntityId) : WidgetNode :=
  let leadNodes : List WidgetNode :=
    if !st.sidebarOpen then
      [buildActionPill theme { widgetId := idBtnFocus, icon := "sidebar", variant := .quiet, hovered := hovered == some idBtnFocus }]
    else []
  let selCount := st.selection.count
  let titleStr :=
    match st.page with
    | .photos => if st.tab == .camera then st.camera.cameraName else "Local Fuji Library"
    | .recipes => "MakerNote Recipes"
    | .backup | .diagnostics => "Sync & Storage"
  let subStr :=
    if selCount > 0 then s!"{selCount} selected"
    else if st.b2SyncBusy && st.b2Total > 0 then
      s!"Syncing {st.b2Done}/{st.b2Total} to B2 & Folio…"
    else if st.camera.speedMbpsX10 > 0 then
      s!"{st.camera.speedMbpsX10 / 10}.{st.camera.speedMbpsX10 % 10} MB/s · {st.camera.phase}"
    else if !st.usbCameraName.isEmpty && st.tab == .camera && st.cameraTiles.isEmpty then
      s!"{st.usbCameraName} connected · ready to scan"
    else st.camera.phase

  let unarchCount := (st.importedTiles.filter (fun t => !t.archivedB2)).length
  let filterTabs : List SegmentedTab := [
    { widgetId := idFilterAll, id := "all", label := "All", count := some (match st.tab with | .camera => st.cameraTiles.length | .imported => st.importedTiles.length) },
    { widgetId := idFilterRaw, id := "raw", label := "RAW", icon := "film" },
    { widgetId := idFilterUnarch, id := "unarch", label := "Unarchived", count := if unarchCount > 0 then some unarchCount else none }
  ]
  let activeFltId := match st.filter with | .all => "all" | .rawOnly => "raw" | .unarchivedB2 => "unarch"
  let centerNodes : List WidgetNode :=
    if st.page == .photos && selCount == 0 && stageW >= 740 then
      [buildSegmentedTabs theme filterTabs activeFltId hovered]
    else []

  let trailNodes : List WidgetNode :=
    if st.page == .photos && selCount > 0 then
      if st.tab == .camera then
        [ buildActionPill theme { widgetId := idBtnCycleFmt, label := st.format.label, icon := "sliders", variant := .subtle, hovered := hovered == some idBtnCycleFmt }
        , buildActionPill theme { widgetId := idBtnImport, label := s!"Import {selCount}", icon := "download", variant := .primary, hovered := hovered == some idBtnImport }
        , buildActionPill theme { widgetId := idBtnStop, label := "Clear", icon := "close", variant := .quiet, hovered := hovered == some idBtnStop }
        , buildActionPill theme { widgetId := idBtnTheme, icon := if st.theme.isDark then "sun" else "moon", variant := .quiet, hovered := hovered == some idBtnTheme }
        ]
      else
        [ buildActionPill theme { widgetId := idBatchStar, label := "Star", icon := "heart", variant := .subtle, hovered := hovered == some idBatchStar }
        , buildActionPill theme { widgetId := idBtnArchiveB2, label := "Sync", icon := "upload", variant := .subtle, hovered := hovered == some idBtnArchiveB2 }
        , buildActionPill theme { widgetId := idBtnOffloadRafs, label := "Free RAFs", icon := "cloud", variant := .subtle, hovered := hovered == some idBtnOffloadRafs }
        , buildActionPill theme { widgetId := idBtnOpenFolio, label := "Folio", icon := "photo", variant := .primary, hovered := hovered == some idBtnOpenFolio }
        , buildActionPill theme { widgetId := idBtnStop, icon := "close", variant := .quiet, hovered := hovered == some idBtnStop }
        ]
    else if st.page == .photos && st.tab == .camera then
      let fmtPill :=
        if stageW >= 760 then
          [buildActionPill theme { widgetId := idBtnCycleFmt, label := st.format.label, icon := "sliders", variant := .subtle, hovered := hovered == some idBtnCycleFmt }]
        else []
      let cta :=
        if st.camera.busy then
          buildActionPill theme { widgetId := idBtnStop, label := if st.previewRunning then "Stop Scan" else "Stop", icon := "close", variant := .danger, hovered := hovered == some idBtnStop }
        else if st.cameraTiles.isEmpty then
          buildActionPill theme { widgetId := idBtnScanUsb, label := "Scan Card", icon := "camera", variant := .primary, hovered := hovered == some idBtnScanUsb }
        else
          buildActionPill theme { widgetId := idBtnImport, label := "Import All", icon := "download", variant := .primary, hovered := hovered == some idBtnImport }
      fmtPill ++
      [ cta
      , buildActionPill theme { widgetId := idBtnBleWifi, icon := "wifi", variant := .quiet, hovered := hovered == some idBtnBleWifi }
      , buildActionPill theme { widgetId := idBtnTheme, icon := if st.theme.isDark then "sun" else "moon", variant := .quiet, hovered := hovered == some idBtnTheme }
      ]
    else
      let primaryBtn :=
        if st.b2SyncBusy then
          buildActionPill theme { widgetId := idBtnArchiveB2, label := if st.b2Total > 0 then s!"Syncing {st.b2Done}/{st.b2Total}" else "Syncing…", icon := "sync", variant := .subtle, hovered := hovered == some idBtnArchiveB2 }
        else if unarchCount > 0 then
          buildActionPill theme { widgetId := idBtnArchiveB2, label := s!"Sync {unarchCount}", icon := "upload", variant := .primary, hovered := hovered == some idBtnArchiveB2 }
        else
          buildActionPill theme { widgetId := idBtnOpenFolio, label := "Open in Folio", icon := "photo", variant := .primary, hovered := hovered == some idBtnOpenFolio }
      [ primaryBtn
      , buildActionPill theme { widgetId := idBtnRefresh, icon := "refresh", variant := .quiet, hovered := hovered == some idBtnRefresh }
      , buildActionPill theme { widgetId := idBtnTheme, icon := if st.theme.isDark then "sun" else "moon", variant := .quiet, hovered := hovered == some idBtnTheme }
      ]

  buildStageTopbar theme stageW titleStr subStr leadNodes centerNodes trailNodes

-- =============================================================================
-- Main `buildFrame` Entry Point
-- =============================================================================

def tileThumbKey (t : PhotoTile) : String :=
  if !t.thumbPath.isEmpty then t.thumbPath else s!"demo://fuji/{t.id}"

/-- Cached grid layout + O(1) tile lookup passed from `Main.lean` so 120Hz scroll frames do
    zero O(N) layout recomputation and zero O(N) per-tile scans. -/
structure CachedGridData where
  placed : Array PlacedTile
  totalContentH : Nat
  tilesById : Std.HashMap Nat PhotoTile

def buildFrame (rt : Runtime.RuntimeState FujiState) (fonts : ExtraFonts)
    (bank : TwoTierImageBank) (spinnerPhase : Nat := 0)
    (cachedGrid? : Option CachedGridData := none)
    (cachedSidebarRows? : Option (Array SidebarRow) := none) :
    IO (Runtime.FrameView × List Runtime.ScrollRegion) := do
  let st := rt.app
  let pal := palette st.theme
  let sc := rt.wayland.scale120
  let (bw, bh) := rt.wayland.deviceBufferSize
  let vw : Int := max 360 ((bw : Int) * (scaleDen : Int) / max 1 (sc : Int))
  let vh : Int := max 240 ((bh : Int) * (scaleDen : Int) / max 1 (sc : Int))
  let hov := rt.hoveredEntity
  let headFont := if fonts.serif.facePtr != 0 then fonts.serif else rt.semiboldFont
  let kFonts := kitFontsOf rt fonts

  -- ===========================================================================
  -- A. FULLSCREEN `#0B0B0C` DARKROOM LIGHTBOX + MAKERNOTE RECIPE INSPECTOR
  -- ===========================================================================
  if let some vid := st.viewerTileId then
    let mut b : Builder := { sc := sc, ac := rt.atlas }
    let tiles := activeTiles st
    let curTile := tiles.find? (fun t => t.id == vid)
    let drBg := pal.darkroom
    let inspW : Int := if st.inspectorOpen then min 330 (vw / 3) else 0
    let stageW := max 200 (vw - inspW)

    b := pushRRect b 0 0 stageW 44 0x121313E6 0 0 1 0 0x262626FF
    let curLiked := curTile.map (isTileLiked st) |>.getD false
    let vTitle := match curTile with
      | some t => s!"{t.stem}  ·  {if t.hasRaw && t.hasJpeg then "JPEG + RAF" else if t.hasRaw then "RAF" else "JPEG"}"
      | none => "Photo Viewer"
    b ← drawText b headFont 16 20 28 0xF4F4F5FF vTitle
    if curTile.any (·.rawOffloaded) then
      b ← drawButton b rt.primaryFont idViewerFetchRaf (stageW - 622) 8 92 28 "↓ Fetch RAF"
            (hov == some idViewerFetchRaf) 0x1E2630FF 0x2A3644FF 0x4A7AA8FF 0xE6F2FFFF 11 6
    b ← drawButton b rt.primaryFont idViewerOpenFolio (stageW - 522) 8 76 28 "Folio"
          (hov == some idViewerOpenFolio) 0x1E1E20FF 0x2C2C2EFF 0x333336FF 0xF4F4F5FF 11 6
    b ← drawButton b rt.primaryFont idViewerOpenFolder (stageW - 438) 8 84 28 "Folder (O)"
          (hov == some idViewerOpenFolder) 0x1E1E20FF 0x2C2C2EFF 0x333336FF 0xF4F4F5FF 11 6
    b ← drawButton b rt.primaryFont idViewerLike (stageW - 346) 8 88 28
          (if curLiked then "★ Folio" else "☆ Star (F)")
          (hov == some idViewerLike)
          (if curLiked then 0x2A2312FF else 0x1E1E20FF)
          (if curLiked then 0x3A3018FF else 0x2C2C2EFF)
          (if curLiked then 0xD9B23AFF else 0x333336FF)
          (if curLiked then 0xD9B23AFF else 0xF4F4F5FF) 11 6
    b ← drawButton b rt.monoFont idViewerPrev (stageW - 250) 8 42 28 "←"
          (hov == some idViewerPrev) 0x1E1E20FF 0x2C2C2EFF 0x333336FF 0xF4F4F5FF 12 6
    b ← drawButton b rt.monoFont idViewerNext (stageW - 202) 8 42 28 "→"
          (hov == some idViewerNext) 0x1E1E20FF 0x2C2C2EFF 0x333336FF 0xF4F4F5FF 12 6
    b ← drawButton b rt.primaryFont idViewerInspector (stageW - 152) 8 80 28 (if st.inspectorOpen then "Hide Info" else "Info (I)")
          (hov == some idViewerInspector) 0x1E1E20FF 0x2C2C2EFF 0x333336FF 0xF4F4F5FF 11 6
    b ← drawButton b rt.primaryFont idViewerClose (stageW - 66) 8 52 28 "Esc"
          (hov == some idViewerClose) 0x2A1A13FF 0x3C2218FF 0xE05D5DFF 0xF4F4F5FF 11 6

    let padV : Int := 26
    let availW := max 100 (stageW - 2 * padV)
    let availH := max 100 (vh - 44 - 2 * padV)
    let slot0Img? := rt.vulkan.images[0]?
    let (imgNatW, imgNatH) : Nat × Nat :=
      match slot0Img? with
      | some im => if im.width > 1 && im.height > 1 then (im.width, im.height) else (curTile.map (fun t => (max 1 t.widthPx, max 1 t.heightPx)) |>.getD (3, 2))
      | none => curTile.map (fun t => (max 1 t.widthPx, max 1 t.heightPx)) |>.getD (3, 2)
    let fitByW_H : Int := (availW * (imgNatH : Int)) / (imgNatW : Int)
    let (drawW, drawH) :=
      if fitByW_H <= availH then (availW, max 40 fitByW_H)
      else (max 40 ((availH * (imgNatW : Int)) / (imgNatH : Int)), availH)
    let imgX := (stageW - drawW) / 2
    let imgY := 44 + padV + (availH - drawH) / 2
    match slot0Img? with
    | some im =>
      if im.hasPixels then
        b := { b with prims := b.prims.push (.image 0 ⟨0, 0, im.width, im.height⟩ (devRect sc imgX imgY drawW drawH) (pxN sc 4) (im.generation + 0x100000)) }
        b := pushQuad b imgX imgY drawW drawH 0 4 1 0xFFFFFF18
      else
        b := pushQuad b imgX imgY drawW drawH 0x1A1918FF 4 1 0x262626FF
        b ← drawCenteredText b rt.monoFont 12 imgX imgY drawW drawH 0x8E8E93FF "Loading full-resolution preview…"
    | none =>
      b := pushQuad b imgX imgY drawW drawH 0x1A1918FF 4 1 0x262626FF
      b ← drawCenteredText b rt.monoFont 12 imgX imgY drawW drawH 0x8E8E93FF "Loading full-resolution preview…"

    if inspW > 0 then
      let ix := stageW
      b := pushRRect b ix 0 inspW vh 0x161618FF 0 0 0 1 0x262626FF
      b ← drawText b rt.primaryFont 10 (ix + 18) 28 0x8E8E93FF "FUJIFILM RECIPE"
      let mut ry : Int := 52
      if st.viewerRecipeRows.isEmpty then
        let fallbackFilm := curTile.map (·.recipeFilm) |>.getD ""
        b ← drawText b headFont 16 (ix + 18) ry 0xF4F4F5FF
              (if fallbackFilm.isEmpty then "MakerNote Pending…" else fallbackFilm)
        ry := ry + 26
      else
        for (k, v) in st.viewerRecipeRows do
          if ry < vh - 160 then
            b ← drawText b rt.primaryFont 11 (ix + 18) ry 0x8E8E93FF k
            b ← drawText b rt.monoFont 11 (ix + 148) ry 0xF4F4F5FF (truncateStr v 22)
            ry := ry + 22
      ry := ry + 14
      b := pushQuad b (ix + 18) ry (inspW - 36) 1 0x262626FF
      ry := ry + 22
      b ← drawText b rt.primaryFont 10 (ix + 18) ry 0x8E8E93FF "EXIF & FILE"
      ry := ry + 24
      if st.viewerExifRows.isEmpty then
        if let some t := curTile then
          b ← drawText b rt.monoFont 11 (ix + 18) ry 0xD8D8D7FF s!"File: {t.stem}"
          ry := ry + 22
          b ← drawText b rt.monoFont 11 (ix + 18) ry 0xD8D8D7FF s!"Size: {formatBytes t.sizeBytes}" "tnum"
      else
        for (k, v) in st.viewerExifRows do
          if ry < vh - 20 then
            b ← drawText b rt.primaryFont 11 (ix + 18) ry 0x8E8E93FF k
            b ← drawText b rt.monoFont 11 (ix + 132) ry 0xD8D8D7FF (truncateStr v 24)
            ry := ry + 22

    return ((b.ac, drBg, b.prims, b.hits.toList, b.focus.toList), [])

  -- ===========================================================================
  -- B. OPERATIONAL SHELL (`LeanUI.Kit.AppShell` + `SidebarTree` + `Toolbar`)
  -- ===========================================================================
  let theme := kitTheme st.theme (frosted := true)
  let shellLayout : ShellLayoutState := { st.shellLayout with sidebarVisible := st.sidebarOpen }
  let sbW : Int := shellLayout.effectiveSidebarWidthPx
  let mainX : Int := sbW
  let mainW : Int := max 240 (vw - sbW)
  let topH : Int := topbarHeightPx -- exact 35px aligned topbar!

  let mut b : Builder := { sc := sc, ac := rt.atlas }
  let mut scrollRegions : List Runtime.ScrollRegion := []
  let hoverBg : Color := if st.theme.isDark then 0x242426FF else 0xECEAE3FF
  let primaryBtnBg : Color := pal.fgStrong
  let primaryBtnHov : Color := if st.theme.isDark then 0xFFFFFFFF else 0x262626FF
  let primaryBtnFg : Color := pal.bg

  match st.page with
  | .photos =>
    let gridPad : Int := 18
    let gridX := mainX + gridPad
    let gridY := topH + 14
    let gridW := max 160 (mainW - 2 * gridPad)
    let visible := activeTiles st

    if visible.isEmpty then
      let emptyTitle :=
        if st.tab == .camera then "No camera card photos loaded yet"
        else "No photos match this filter"
      let emptyHint :=
        if st.tab == .camera then "Click 'Scan Card' (or press S) to browse your Fujifilm X100VI / X-T5 over USB-C or BLE → Wi-Fi."
        else s!"Library folder: {if st.photosDir.isEmpty then "~/Pictures/fuji" else st.photosDir}"
      b ← drawText b headFont 22 (gridX + 12) (gridY + 48) pal.fgStrong emptyTitle
      b ← drawText b rt.primaryFont 13 (gridX + 12) (gridY + 76) pal.fgMuted emptyHint
    else
      -- Editorial heading (`Michelangelus` serif + tabular `Lilex` shot & selection summary)
      let hdrLabel :=
        if st.tab == .camera then s!"{st.camera.cameraName} · SD Card"
        else "Imported Fujifilm Roll"
      let (bHdr, advW) ← drawTextAdv b headFont 20 gridX (gridY + 22) pal.fgStrong hdrLabel
      b := bHdr
      let hdrSub :=
        if st.selection.count > 0 then s!"{st.selection.count} of {visible.length} selected"
        else s!"{visible.length} frames"
      b ← drawText b rt.monoFont 11 (gridX + advW + 12) (gridY + 21) pal.fgSubtle hdrSub "tnum"

      let tilesTopY := gridY + 36
      let tilesViewH := max 100 (vh - tilesTopY - 12)
      let (placedArr, totalContentH, tileLookup) : Array PlacedTile × Nat × (Nat → Option PhotoTile) :=
        match cachedGrid? with
        | some cg => (cg.placed, cg.totalContentH, fun id => cg.tilesById.get? id)
        | none =>
          let placedList := layoutJustifiedGrid visible st.rowHeightPx 10 gridW.toNat
          let arr := placedList.toArray
          let tot := arr.foldl (fun acc p => max acc (p.y + p.h + 24)) 0
          let mp : Std.HashMap Nat PhotoTile := visible.foldl (fun acc t => acc.insert t.id t) {}
          (arr, tot, fun id => mp.get? id)
      let maxScrollPx : Nat := if totalContentH > tilesViewH.toNat then totalContentH - tilesViewH.toNat else 0
      let limitYSub : SubPx := maxScrollPx * subPerPx
      let effScrollSub : SubPx := min st.scrollYSub limitYSub
      let effScrollInt : Int := effScrollSub
      let scrollPx : Int := effScrollSub / subPerPx
      let gridBoundsSub : Rect := subRect mainX tilesTopY mainW tilesViewH
      let gridDragActive : Bool := rt.activeScrollbarDrag.any (·.regionId == idGridScroll)

      scrollRegions :=
        [{ id := idGridScroll
           bounds := gridBoundsSub
           limitY := limitYSub
           offsetY := effScrollSub
           hasScrollbar := limitYSub > 0 }]

      b := { b with prims := b.prims.push (.clipPush (devRect sc gridX tilesTopY gridW tilesViewH)) }
      let multiActive := !st.selection.selected.isEmpty
      let startIdx := firstVisibleTileIdx placedArr (scrollPx - 20)
      let maxVisY : Int := tilesTopY + tilesViewH + 20
      let tilesTopYSub : Int := sub tilesTopY
      let clipTopSub : Int := sub tilesTopY
      let clipBotSub : Int := sub (tilesTopY + tilesViewH)

      for idx in [startIdx:placedArr.size] do
        let p := placedArr[idx]!
        let tx : Int := gridX + (p.x : Int)
        let ty : Int := tilesTopY + (p.y : Int) - scrollPx
        if ty > maxVisY then
          break
        let txSub : Int := sub tx
        let tySub : Int := tilesTopYSub + sub (p.y : Int) - effScrollInt
        let tw : Int := p.w
        let th : Int := p.h
        let twSub : Int := sub tw
        let thSub : Int := sub th
        if ty + th >= tilesTopY - 20 then
          let tileOpt := tileLookup p.id
          let tileEnt : EntityId := idTileBase + p.id
          let isSel := st.selection.isSelected p.id
          let isHov := hov == some tileEnt
          let dstDev := devRectSub sc txSub tySub twSub thSub
          let radDev := pxN sc pal.photoCornerPx
          let key := tileOpt.map tileThumbKey |>.getD s!"demo://fuji/{p.id}"

          match bank.thumbs.peekSheetCrop? key dstDev.w.toNat dstDev.h.toNat with
          | some (sheetCrop, sheetGen) =>
            b := { b with prims := b.prims.push (.image 0 sheetCrop dstDev radDev sheetGen) }
          | none =>
            b := pushQuadSub b txSub tySub twSub thSub pal.surfaceElevated pal.photoCornerPx 1 pal.border

          -- Subtle bottom gradient vignette so film recipe & stem metadata read crisply
          if th >= 72 then
            let stripDev := devRectSub sc txSub (tySub + thSub - sub 28) twSub (sub 28)
            b := { b with prims := b.prims.push (.linear stripDev 0x00000000 0x000000A8 180 radDev) }

          -- Multi-selection 2px accent ring + top-left check badge
          if isSel then
            b := pushQuadSub b txSub tySub twSub thSub 0 pal.photoCornerPx 2 pal.accent
            b := pushQuadSub b (txSub + sub 8) (tySub + sub 8) (sub 20) (sub 20) pal.accent 10 2 0xFFFFFFFF
            b := drawKitIconInBoxSub b "check" (txSub + sub 8) (tySub + sub 8) (sub 20) (sub 20) 12 0xFFFFFFFF 18
          else if isHov || multiActive then
            if isHov then
              b := pushQuadSub b txSub tySub twSub thSub 0 pal.photoCornerPx 1 0xFFFFFF99
            b := pushQuadSub b (txSub + sub 8) (tySub + sub 8) (sub 20) (sub 20) 0x0B0B0C68 10 1 0xFFFFFFB8

          let hitY0Sub := max clipTopSub tySub
          let hitY1Sub := min clipBotSub (tySub + thSub)
          if hitY1Sub > hitY0Sub then
            b := pushHitSub b tileEnt txSub hitY0Sub twSub (hitY1Sub - hitY0Sub)

          if let some t := tileOpt then
            let liked := isTileLiked st t
            let badge := t.badge
            if liked then
              let hxSub := if isSel || isHov || multiActive then txSub + sub 32 else txSub + sub 8
              b := pushQuadSub b hxSub (tySub + sub 8) (sub 20) (sub 20) 0x101013C4 10 1 0xFFFFFF24
              b := drawKitIconInBoxSub b "heart" hxSub (tySub + sub 8) (sub 20) (sub 20) 12 0xEF7F8BFF 18
            if !badge.isEmpty then
              let badgeW := if badge.length > 3 then 42 else 34
              let bxSub := txSub + twSub - sub (badgeW + 8)
              b := pushQuadSub b bxSub (tySub + sub 8) (sub badgeW) (sub 18) 0x0B0B0CD0 5
              b ← drawCenteredTextSub b rt.monoFont 9 bxSub (tySub + sub 8) (sub badgeW) (sub 18)
                    (if t.rawOffloaded then 0x7AB8FFFF else pal.accent) badge
            if st.tab == .imported then
              let badgeW := if badge.isEmpty then 0 else if badge.length > 3 then 46 else 38
              let gxSub := txSub + twSub - sub (badgeW + 18)
              let dotCol : Color := if t.archivedB2 then pal.good else 0xE5A93CFF
              b := pushQuadSub b gxSub (tySub + sub 12) (sub 10) (sub 10) 0x0B0B0CCC 5
              b := pushQuadSub b (gxSub + sub 2) (tySub + sub 14) (sub 6) (sub 6) dotCol 3
            let maxCapChars : Nat := max 8 ((tw.toNat - 16) / 7)
            let rawCap := if t.recipeFilm.isEmpty then t.stem else s!"{t.stem} · {t.recipeFilm}"
            b ← drawTextSub b rt.monoFont 10 (txSub + sub 10) (tySub + thSub - sub 9) 0xF4F4F5FF (truncateStr rawCap maxCapChars)

      b := { b with prims := b.prims.push .clipPop }
      if limitYSub > 0 then
        let sbPrims := overlayScrollbarPrims sc st.theme.isDark gridBoundsSub limitYSub effScrollSub
          st.gridScrollbar st.nowMs gridDragActive
        if !sbPrims.isEmpty then
          b := { b with prims := b.prims ++ sbPrims }

  | .recipes =>
    let listX := mainX + 20
    let listY := topH + 18
    let listW := mainW - 40
    let listH := max 120 (vh - listY - 16)
    b ← drawText b headFont 22 listX (listY + 20) pal.fgStrong s!"Fujifilm MakerNote Recipes ({st.recipes.length})"
    let cardsY := listY + 36
    let cardsH := max 80 (listH - 36)
    let rowH : Int := 84
    let totalH : Nat := st.recipes.length * (rowH.toNat + 10)
    let maxScrollPx : Nat := if totalH > cardsH.toNat then totalH - cardsH.toNat else 0
    let limitYSub : SubPx := maxScrollPx * subPerPx
    let effScrollSub : SubPx := min st.scrollYSub limitYSub
    let effScrollInt : Int := effScrollSub
    let listBoundsSub : Rect := subRect mainX cardsY mainW cardsH
    let listDragActive : Bool := rt.activeScrollbarDrag.any (·.regionId == idGridScroll)
    scrollRegions :=
      [{ id := idGridScroll, bounds := listBoundsSub
         limitY := limitYSub, offsetY := effScrollSub, hasScrollbar := limitYSub > 0 }]
    b := { b with prims := b.prims.push (.clipPush (devRect sc listX cardsY listW cardsH)) }
    if st.recipes.isEmpty then
      b ← drawText b rt.primaryFont 13 (listX + 4) (cardsY + 28) pal.fgMuted "No Fujifilm MakerNote recipes indexed yet."
    else
      let mut rySub : Int := sub cardsY - effScrollInt
      let rowHSub : Int := sub rowH
      let cardsTopSub : Int := sub cardsY
      let cardsBotSub : Int := sub (cardsY + cardsH)
      let listXSub : Int := sub listX
      let listWSub : Int := sub listW
      for rg in st.recipes do
        if rySub + rowHSub >= cardsTopSub && rySub <= cardsBotSub then
          b := pushQuadSub b listXSub rySub listWSub rowHSub pal.surface 8 1 pal.border
          let rKey := if !rg.thumbPath.isEmpty then rg.thumbPath else s!"recipe://{rg.film}"
          match bank.thumbs.peekSheetCrop? rKey 96 64 with
          | some (crop, gen) =>
            b := { b with prims := b.prims.push (.image 0 crop (devRectSub sc (listXSub + sub 10) (rySub + sub 10) (sub 96) (sub 64)) (pxN sc 4) gen) }
          | none =>
            b := pushQuadSub b (listXSub + sub 10) (rySub + sub 10) (sub 96) (sub 64) pal.surfaceElevated 4
          b ← drawTextSub b headFont 17 (listXSub + sub 120) (rySub + sub 28) pal.fgStrong rg.film
          b ← drawTextSub b rt.monoFont 11 (listXSub + listWSub - sub 110) (rySub + sub 27) pal.accent s!"{rg.count} photos" "tnum"
          b ← drawTextSub b rt.monoFont 11 (listXSub + sub 120) (rySub + sub 50) pal.fgMuted (truncateStr rg.signature 86)
          b ← drawTextSub b rt.monoFont 10 (listXSub + sub 120) (rySub + sub 68) pal.fgSubtle s!"Sample: {rg.sampleStem}"
        rySub := rySub + rowHSub + sub 10
    b := { b with prims := b.prims.push .clipPop }
    if limitYSub > 0 then
      let sbPrims := overlayScrollbarPrims sc st.theme.isDark listBoundsSub limitYSub effScrollSub
        st.gridScrollbar st.nowMs listDragActive
      if !sbPrims.isEmpty then
        b := { b with prims := b.prims ++ sbPrims }

  | .backup | .diagnostics =>
    let cx := mainX + 24
    let cy := topH + 20
    let cw := min 760 (mainW - 48)
    let unarchCount := (st.importedTiles.filter (fun t => !t.archivedB2)).length
    b ← drawText b headFont 22 cx (cy + 20) pal.fgStrong "Sync, Storage & Tools"

    -- Card 1: Backblaze B2 & Folio Auto-Sync (daemon-owned with backoff retry)
    let c1Y := cy + 36
    b := pushQuad b cx c1Y cw 122 pal.surface 10 1 pal.border
    b ← drawText b rt.semiboldFont 14 (cx + 18) (c1Y + 26) pal.fgStrong "Backblaze B2 & Folio Photos Sync"
    let remoteTxt := if st.b2Remote.isEmpty then "Not configured (local Folio sync only)" else st.b2Remote
    let statsTxt := s!"{remoteTxt}  ·  {st.archivedCount}/{max st.totalFiles st.importedTiles.length} archived  ·  {unarchCount} pending"
    b ← drawText b rt.monoFont 11 (cx + 18) (c1Y + 48) pal.fgMuted (truncateStr statsTxt 88) "tnum"
    if !st.b2LastError.isEmpty then
      b ← drawText b rt.monoFont 10 (cx + 18) (c1Y + 64) pal.bad (truncateStr s!"Last error: {st.b2LastError}" 90)
    b ← drawButton b rt.semiboldFont idBtnArchiveB2 (cx + 18) (c1Y + 74) 172 34
          (if st.b2SyncBusy then "Syncing…" else "Sync Now to B2 & Folio")
          (hov == some idBtnArchiveB2) primaryBtnBg primaryBtnHov 0 primaryBtnFg 12 7
    b ← drawButton b rt.primaryFont idBtnAutoSync (cx + 200) (c1Y + 74) 168 34
          (if st.autoSyncEnabled then "Auto-Sync: ON" else "Auto-Sync: OFF")
          (hov == some idBtnAutoSync) pal.surfaceElevated hoverBg (if st.autoSyncEnabled then pal.good else pal.border) pal.fgStrong 12 7
    b ← drawButton b rt.primaryFont idBtnOpenFolio (cx + 378) (c1Y + 74) 140 34 "Open in Folio"
          (hov == some idBtnOpenFolio) pal.surfaceElevated hoverBg pal.border pal.fgStrong 12 7

    -- Card 2: Safe Local RAF Offload (verified in B2)
    let c2Y := c1Y + 136
    b := pushQuad b cx c2Y cw 112 pal.surface 10 1 pal.border
    b ← drawText b rt.semiboldFont 14 (cx + 18) (c2Y + 26) pal.fgStrong "Local Disk & Safe RAF Offload"
    let offloadDesc :=
      s!"Reclaimable: {formatBytes st.offloadableRafBytes}  ·  Already in B2 cloud: {st.offloadedRafsCount} RAF(s)  (keeps local JPEGs & Folio intact)"
    b ← drawText b rt.monoFont 11 (cx + 18) (c2Y + 48) pal.fgMuted (truncateStr offloadDesc 88) "tnum"
    b ← drawButton b rt.primaryFont idBtnOffloadRafs (cx + 18) (c2Y + 66) 240 34
          (if st.offloadableRafBytes > 0 then s!"Free Local RAFs ({formatBytes st.offloadableRafBytes})" else "Free Local RAFs (verified in B2)")
          (hov == some idBtnOffloadRafs) pal.surfaceElevated hoverBg pal.border pal.fgStrong 12 7

    -- Card 3: BLE Camera Settings Backup + Hardware Diagnostics
    let c3Y := c2Y + 126
    b := pushQuad b cx c3Y cw 114 pal.surface 10 1 pal.border
    b ← drawText b rt.semiboldFont 14 (cx + 18) (c3Y + 26) pal.fgStrong "Camera Maintenance (BLE Backup & USB Diagnostics)"
    let bleTxt :=
      if !st.bleCameraName.isEmpty then s!"Nearby BLE: {st.bleCameraName} [{st.bleCameraAddr}]  ·  Saved backups: {st.backups.length}"
      else s!"Saved BLE backups: {st.backups.length}  ·  USB: {if st.usbCameraName.isEmpty then "none" else st.usbCameraName}"
    b ← drawText b rt.monoFont 11 (cx + 18) (c3Y + 48) pal.fgMuted (truncateStr bleTxt 88) "tnum"
    b ← drawButton b rt.primaryFont idBtnBackupRun (cx + 18) (c3Y + 66) 174 34 "BLE Settings Backup"
          (hov == some idBtnBackupRun) pal.surfaceElevated hoverBg pal.border pal.fgStrong 12 7
    b ← drawButton b rt.primaryFont idBtnCompareRun (cx + 202) (c3Y + 66) 176 34 "VirtualBody Compare"
          (hov == some idBtnCompareRun) pal.surfaceElevated hoverBg pal.border pal.fgStrong 12 7
    b ← drawButton b rt.primaryFont idBtnSpeedTest (cx + 388) (c3Y + 66) 148 34 "USB Speed Test"
          (hov == some idBtnSpeedTest) pal.surfaceElevated hoverBg pal.border pal.fgStrong 12 7

    if !st.diagLines.isEmpty then
      let termY := c3Y + 128
      let termH := max 80 (vh - termY - 16)
      if termH >= 80 then
        b := pushQuad b cx termY cw termH pal.surface 10 1 pal.border
        b := { b with prims := b.prims.push (.clipPush (devRect sc cx termY cw termH)) }
        let mut ly := termY + 22
        for line in st.diagLines do
          if ly < termY + termH - 8 then
            let col :=
              if line.startsWith "OK" || line.startsWith "USB" then pal.good
              else if line.startsWith "ERR" || line.startsWith "FAIL" then pal.bad
              else pal.fg
            b ← drawText b rt.monoFont 11 (cx + 14) ly col (truncateStr line 104)
          ly := ly + 18
        b := { b with prims := b.prims.push .clipPop }

  let sbSel := ({} : SelectionState String).plainClick (activeSidebarId st)
  let stageTopbar := buildFujiStageTopbar theme st mainW.toNat hov
  let stageRoot :=
    WidgetNode.box
      (BoxStyle.col 0 |>.withFixedSize (pxToSub mainW.toNat) (pxToSub vh.toNat))
      [stageTopbar]
  let topbarCfg : SidebarTopbarConfig := {
    showToggle := true
    showBackForward := false
    showSearch := true
    showNew := false
  }
  let sbDragActive : Bool := rt.activeScrollbarDrag.any (·.regionId == sidebarScrollId)
  let shellSpec : AppShellFrameSpec := {
    theme := theme
    layout := shellLayout
    topbar := topbarCfg
    sidebarRows := cachedSidebarRows?.getD (buildFujiSidebarRows st)
    sidebarSelection := sbSel
    sidebarScrollYPx := st.sidebarScroll.offsetPx
    sidebarScrollSub := some st.sidebarScroll.offsetSub
    sidebarScrollbar := st.sidebarScrollbar
    sidebarScrollbarDragging := sbDragActive
    nowMs := st.nowMs
    hoveredHitId := hov
    spinnerPhase := spinnerPhase
    stageWidget := some stageRoot
    stageCustomPrims := b.prims
    stageCustomHitsSub := b.hits.toList
    contextMenu := st.kitContextMenu
    palette := st.kitPalette
    paletteItems := if st.kitPalette.isOpen then buildPaletteCatalog st else #[]
    focus := rt.focus
  }

  let ((acFinal, clearCol, shellPrims, shellHits, shellFocus), shellScrollBoxes) ←
    composeAppShellSceneWithScroll (toTreeShaper kFonts) b.ac bw bh sc shellSpec
  let allScrollRegions :=
    if st.kitContextMenu.isSome || st.kitPalette.isOpen then []
    else toScrollRegions shellScrollBoxes ++ scrollRegions

  let finalPrims : Scene :=
    if rt.wayland.headless && shellLayout.sidebarVisible then
      let sbDevW := shellLayout.effectiveSidebarWidthDev sc
      let c0 : Color := if st.theme.isDark then 0x1E2430FF else 0xEAE6DCFF
      let c1 : Color := if st.theme.isDark then 0x151820FF else 0xDFDBD0FF
      #[.linear ⟨0, 0, (sbDevW : Int), (bh : Int)⟩ c0 c1 135 0] ++ shellPrims
    else
      shellPrims
  let finalClear : Color := if rt.wayland.headless then pal.bg else clearCol

  return ((acFinal, finalClear, finalPrims, shellHits, shellFocus ++ b.focus.toList), allScrollRegions)

end FujiDesktop.Ui
