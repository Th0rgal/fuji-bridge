import LeanUI.Defs
import LeanUI.Kernel
import LeanUI.Text
import LeanUI.Runtime
import FujiDesktop.Theme
import FujiDesktop.State
import FujiDesktop.GridLayout
/-!
# FujiDesktop.Ui — Pure Lean 4 + `LeanUI` scene builder (Orb Obsidian Dark & Quiet Ink Light)
-/
namespace FujiDesktop.Ui

open LeanUI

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
def idViewerClose : EntityId := 40
def idViewerPrev : EntityId := 41
def idViewerNext : EntityId := 42
def idViewerInspector : EntityId := 43
def idViewerLike : EntityId := 44
def idGridScroll : EntityId := 50
def idPaletteBackdrop : EntityId := 60
def idPaletteActionBase : EntityId := 70
def idTileBase : EntityId := 10000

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
  else (s.take (maxChars - 1)).toString ++ "…"

private structure Builder where
  sc : Nat
  ac : Text.GlyphAtlasCache
  prims : Scene := #[]
  hits : Array (EntityId × Rect) := #[]
  focus : Array EntityId := #[]

private def px (sc : Nat) (n : Int) : Int := (n * (sc : Int)) / (scaleDen : Int)
private def pxN (sc : Nat) (n : Nat) : Nat := (n * sc) / scaleDen
private def sub (n : Int) : Int := n * (subPerPx : Int)

private def devRect (sc : Nat) (x y w h : Int) : Rect :=
  { x := px sc x, y := px sc y, w := px sc w, h := px sc h }

private def subRect (x y w h : Int) : Rect :=
  { x := sub x, y := sub y, w := sub w, h := sub h }

private def pushQuad (b : Builder) (x y w h : Int) (fill : Color) (rad : Nat := 0)
    (bw : Nat := 0) (border : Color := 0) : Builder :=
  let bwPx := if bw > 0 then max 1 (pxN b.sc bw) else 0
  { b with prims := b.prims.push (.quad (devRect b.sc x y w h) fill (pxN b.sc rad) bwPx border) }

private def pushRRect (b : Builder) (x y w h : Int) (fill : Color)
    (bt br bb bl : Nat) (border : Color) : Builder :=
  let s (v : Nat) := if v > 0 then max 1 (pxN b.sc v) else 0
  { b with prims := b.prims.push (.rrect (devRect b.sc x y w h) fill (0, 0, 0, 0) (s bt, s br, s bb, s bl) border) }

private def pushHit (b : Builder) (id : EntityId) (x y w h : Int) : Builder :=
  { b with hits := b.hits.push (id, subRect x y w h), focus := b.focus.push id }

private def drawText (b : Builder) (font : Text.FontHandle) (pt : Nat)
    (x y : Int) (col : Color) (txt : String) (features : String := "") : IO Builder := do
  if txt.isEmpty || font.facePtr == 0 then return b
  let (ac', _, glyphs) ← Text.layoutTextRun b.ac font (pt * subPerPx) b.sc (sub x) (sub y) col txt features
  return { b with ac := ac', prims := b.prims ++ glyphs }

private def drawPill (b : Builder) (font : Text.FontHandle) (id : EntityId)
    (x y w h : Int) (label : String) (active hovered : Bool)
    (bgNorm bgAct bgHov border fgNorm fgAct : Color) (pt : Nat := 12) : IO Builder := do
  let fill := if active then bgAct else if hovered then bgHov else bgNorm
  let fg := if active then fgAct else fgNorm
  let b1 := pushQuad b x y w h fill 6 1 border
  let b2 := pushHit b1 id x y w h
  let textX := x + 10
  let textY := y + (h / 2) + 4
  drawText b2 font pt textX textY fg label

private def drawButton (b : Builder) (font : Text.FontHandle) (id : EntityId)
    (x y w h : Int) (label : String) (hovered : Bool)
    (fill fillHov border fg : Color) (pt : Nat := 13) (rad : Nat := 8) : IO Builder := do
  let f := if hovered then fillHov else fill
  let b1 := pushQuad b x y w h f rad (if border == 0 then 0 else 1) border
  let b2 := pushHit b1 id x y w h
  let estW : Int := (label.length : Int) * (pt : Int) * 56 / 100
  let tx := max (x + 10) (x + (w - estW) / 2)
  let ty := y + (h / 2) + 5
  drawText b2 font pt tx ty fg label

def paletteActions : List (String × String) :=
  [ ("Scan Camera (USB)", "S")
  , ("Import Selected / All", "I")
  , ("Import All New", "Shift+I")
  , ("Connect Camera via BLE -> Wi-Fi", "W")
  , ("Switch Tab: Camera", "1")
  , ("Switch Tab: Imported", "2")
  , ("Toggle Dark / Light Theme", "T")
  , ("Open Recipes", "R")
  , ("Open Settings Backup", "B")
  , ("Open Diagnostics", "D")
  , ("Archive Library to B2 (Dry-Run)", "A")
  , ("Refresh Library", "F5")
  ]

def buildFrame (rt : Runtime.RuntimeState FujiState) :
    IO (Runtime.FrameView × List Runtime.ScrollRegion) := do
  let st := rt.app
  let pal := palette st.theme
  let sc := rt.wayland.scale120
  let (bw, bh) := rt.wayland.deviceBufferSize
  let vw : Int := max 320 ((bw : Int) * (scaleDen : Int) / max 1 (sc : Int))
  let vh : Int := max 240 ((bh : Int) * (scaleDen : Int) / max 1 (sc : Int))
  let hov := rt.hoveredEntity

  let mut b : Builder := { sc := sc, ac := rt.atlas }

  let sidebarW : Int := if st.sidebarOpen then min 296 (vw / 3) else 0
  let primaryBtnBg := pal.fgStrong
  let primaryBtnHov := if st.theme == .dark then 0xFFFFFFFF else 0x262626FF
  let primaryBtnFg := pal.bg
  let cardBorder := if st.theme == .dark then 0x262626FF else pal.border
  let hoverBg := if st.theme == .dark then 0x242426FF else 0xE6E4DCFF
  let activePillBg := if st.theme == .dark then 0x28282BFF else 0xE2E0D8FF

  -- =========================================================================
  -- 1. LEFT SIDEBAR (Orb Obsidian / Quiet Ink split-pane)
  -- =========================================================================
  if sidebarW > 0 then
    b := pushRRect b 0 0 sidebarW vh pal.bgSidebar 0 1 0 0 cardBorder

    -- Brand header
    b := pushQuad b 16 16 10 10 (if st.daemonOnline then pal.good else pal.amber) 5
    b ← drawText b rt.semiboldFont 15 34 26 pal.fgStrong "Fuji Bridge"
    if sidebarW >= 285 then
      b ← drawText b rt.monoFont 10 124 25 pal.fgSubtle "v2 · lean-ui"

    -- Theme toggle button (top right of sidebar)
    let themeLabel := if st.theme == .dark then "Light" else "Dark"
    b ← drawButton b rt.primaryFont idBtnTheme (sidebarW - 68) 11 52 24 themeLabel
          (hov == some idBtnTheme) pal.surface hoverBg cardBorder pal.fgMuted 11 6

    -- CAMERA CARD
    let cardX : Int := 14
    let cardW : Int := sidebarW - 28
    let cardY : Int := 48
    let cardH : Int := 242
    b := pushQuad b cardX cardY cardW cardH pal.surface 10 1 cardBorder

    -- Status dot + Camera title
    let dotCol :=
      if st.camera.busy then pal.amber
      else if st.camera.link != .none || !st.usbCameraName.isEmpty then pal.good
      else pal.fgSubtle
    b := pushQuad b (cardX + 14) (cardY + 18) 9 9 dotCol 5
    let camTitle :=
      if !st.usbCameraName.isEmpty then truncateStr st.usbCameraName 22
      else if !st.bleCameraName.isEmpty then truncateStr st.bleCameraName 22
      else st.camera.cameraName
    b ← drawText b rt.semiboldFont 14 (cardX + 30) (cardY + 27) pal.fgStrong camTitle

    let linkLabel :=
      if !st.usbCameraName.isEmpty then "USB-C PTP · Ready"
      else if !st.bleCameraName.isEmpty then "BLE Nearby · " ++ truncateStr st.bleCameraAddr 12
      else if st.camera.link == .wifi then "Wi-Fi PTP · 192.168.0.1"
      else "Plug USB-C or wake BLE"
    b ← drawText b rt.monoFont 11 (cardX + 14) (cardY + 46) pal.fgMuted linkLabel

    -- Phase / telemetry row
    let battTxt := match st.camera.batteryPct with
      | some pct => s!"BAT {pct}%"
      | none => if !st.usbCameraName.isEmpty then "USB DIRECT" else "IDLE"
    let speedTxt :=
      if st.camera.speedMbpsX10 > 0 then
        s!"{st.camera.speedMbpsX10 / 10}.{st.camera.speedMbpsX10 % 10} MB/s"
      else truncateStr st.camera.phase 18
    b ← drawText b rt.monoFont 11 (cardX + 14) (cardY + 66) pal.accent battTxt "tnum"
    b ← drawText b rt.monoFont 11 (cardX + 112) (cardY + 66) pal.fgMuted speedTxt "tnum"

    -- Progress bar when busy or completed
    b := pushQuad b (cardX + 14) (cardY + 78) (cardW - 28) 4 pal.surfaceElevated 2
    let pctW : Int :=
      if st.camera.totalCount > 0 then
        ((cardW - 28) * (min st.camera.doneCount st.camera.totalCount : Int)) / (st.camera.totalCount : Int)
      else if st.camera.busy then (cardW - 28) / 3
      else 0
    if pctW > 0 then
      b := pushQuad b (cardX + 14) (cardY + 78) pctW 4 (if st.camera.busy then pal.amber else pal.good) 2

    -- Import format segmented pills (JPG | J+R | RAW)
    b ← drawText b rt.primaryFont 10 (cardX + 14) (cardY + 100) pal.fgSubtle "FORMAT"
    let fmtW := (cardW - 28 - 12) / 3
    let fmtY := cardY + 108
    b ← drawPill b rt.monoFont idFmtJpg (cardX + 14) fmtY fmtW 26 "JPG"
          (st.format == .jpgOnly) (hov == some idFmtJpg) pal.bg activePillBg hoverBg cardBorder pal.fgMuted pal.fgStrong 11
    b ← drawPill b rt.monoFont idFmtJpgRaw (cardX + 14 + fmtW + 6) fmtY fmtW 26 "J+R"
          (st.format == .jpgAndRaw) (hov == some idFmtJpgRaw) pal.bg activePillBg hoverBg cardBorder pal.fgMuted pal.fgStrong 11
    b ← drawPill b rt.monoFont idFmtRaw (cardX + 14 + 2 * (fmtW + 6)) fmtY fmtW 26 "RAW"
          (st.format == .rawOnly) (hov == some idFmtRaw) pal.bg activePillBg hoverBg cardBorder pal.fgMuted pal.fgStrong 11

    -- Primary CTA: Import Selected (even while previews stream!) / Stop / Scan Camera
    let ctaY := cardY + 146
    let selCount := st.selectedIds.length
    if st.tab == .camera && selCount > 0 then
      b ← drawButton b rt.semiboldFont idBtnImport (cardX + 14) ctaY (cardW - 28) 36
            s!"Import Selected ({selCount})"
            (hov == some idBtnImport) pal.accent pal.accent 0 0x0B0B0CFF 13 8
    else if st.camera.busy then
      b ← drawButton b rt.semiboldFont idBtnStop (cardX + 14) ctaY (cardW - 28) 36
            (if st.previewRunning then "Stop Preview Scan" else "Stop Transfer")
            (hov == some idBtnStop) pal.bad pal.bad 0 0xFFFFFFFF 13 8
    else
      b ← drawButton b rt.semiboldFont idBtnScanUsb (cardX + 14) ctaY (cardW - 28) 36 "Scan Camera Card"
            (hov == some idBtnScanUsb) primaryBtnBg primaryBtnHov 0 primaryBtnFg 13 8

    -- Secondary CTAs: Import All (or Stop when previewing with selection) + BLE Wi-Fi
    let secY := cardY + 190
    let halfW := (cardW - 28 - 8) / 2
    if st.tab == .camera && selCount > 0 then
      b ← drawButton b rt.primaryFont idBtnStop (cardX + 14) secY halfW 34
            (if st.previewRunning then "Stop Scan" else "Clear Sel")
            (hov == some idBtnStop) pal.surfaceElevated hoverBg cardBorder pal.fgMuted 12 8
    else
      b ← drawButton b rt.primaryFont idBtnImport (cardX + 14) secY halfW 34 "Import All"
            (hov == some idBtnImport) pal.surfaceElevated hoverBg cardBorder pal.fgStrong 12 8
    b ← drawButton b rt.primaryFont idBtnBleWifi (cardX + 14 + halfW + 8) secY halfW 34 "BLE Wi-Fi"
          (hov == some idBtnBleWifi) pal.surfaceElevated hoverBg cardBorder pal.fgMuted 12 8

    -- LIBRARY CARD
    let libY := cardY + cardH + 14
    let libH : Int := 134
    b := pushQuad b cardX libY cardW libH pal.surface 10 1 cardBorder
    b ← drawText b rt.primaryFont 10 (cardX + 14) (libY + 20) pal.fgSubtle "LOCAL LIBRARY"
    let dirDisp := if st.photosDir.isEmpty then "~/Pictures/fuji" else truncateStr st.photosDir 28
    b ← drawText b rt.monoFont 11 (cardX + 14) (libY + 38) pal.fg dirDisp
    b ← drawText b rt.monoFont 12 (cardX + 14) (libY + 58) pal.fgStrong
          s!"{st.importedTiles.length} shots · {st.totalFiles} files" "tnum"
    let b2Status :=
      if st.b2Remote.isEmpty then "B2 archive opt-in (local-only)"
      else s!"B2: {st.archivedCount}/{st.totalFiles} archived"
    b ← drawText b rt.monoFont 10 (cardX + 14) (libY + 76) (if st.archivedCount > 0 then pal.good else pal.fgMuted) b2Status
    b ← drawButton b rt.primaryFont idBtnArchiveB2 (cardX + 14) (libY + 90) (cardW - 28) 30 "Archive to B2 (Dry-Run)"
          (hov == some idBtnArchiveB2) pal.surfaceElevated hoverBg cardBorder pal.fgMuted 11 7

    -- STATUS MESSAGE BOX
    let msgY := libY + libH + 12
    b ← drawText b rt.monoFont 10 (cardX + 6) (msgY + 14) pal.fgMuted (truncateStr st.statusMessage 34)

    -- NAVIGATION FOOTER
    let navH : Int := 168
    let navY := max (msgY + 28) (vh - navH)
    b := pushRRect b 0 navY sidebarW 1 cardBorder 1 0 0 0 cardBorder
    let navItems : List (EntityId × AppPage × String × String) :=
      [ (idNavPhotos, .photos, "Photos", s!"{st.importedTiles.length}")
      , (idNavRecipes, .recipes, "Recipes", s!"{st.recipes.length}")
      , (idNavBackup, .backup, "Settings Backup", s!"{st.backups.length}")
      , (idNavDiagnostics, .diagnostics, "Diagnostics", "")
      ]
    let mut ny := navY + 12
    for (nid, pg, lbl, badge) in navItems do
      let isAct := st.page == pg
      let bg := if isAct then activePillBg else if hov == some nid then hoverBg else 0
      if bg != 0 then
        b := pushQuad b 12 ny (sidebarW - 24) 32 bg 7
      b := pushHit b nid 12 ny (sidebarW - 24) 32
      b ← drawText b (if isAct then rt.semiboldFont else rt.primaryFont) 13 24 (ny + 21)
            (if isAct then pal.fgStrong else pal.fgMuted) lbl
      if !badge.isEmpty then
        b ← drawText b rt.monoFont 11 (sidebarW - 48) (ny + 20) pal.fgSubtle badge "tnum"
      ny := ny + 36

  -- =========================================================================
  -- 2. MAIN COLUMN HEADER BAR
  -- =========================================================================
  let mainX := sidebarW
  let mainW := max 120 (vw - sidebarW)
  let topH : Int := 52
  b := pushRRect b mainX 0 mainW topH pal.bg 0 0 1 0 cardBorder

  let mut scrollRegions : List Runtime.ScrollRegion := []

  match st.page with
  | .photos =>
    -- Segmented tabs: Camera | Imported
    let tabX := mainX + 18
    b ← drawPill b rt.semiboldFont idTabCamera tabX 12 96 28 s!"Camera ({st.cameraTiles.length})"
          (st.tab == .camera) (hov == some idTabCamera) pal.surface activePillBg hoverBg cardBorder pal.fgMuted pal.fgStrong 12
    b ← drawPill b rt.semiboldFont idTabImported (tabX + 102) 12 116 28 s!"Imported ({st.importedTiles.length})"
          (st.tab == .imported) (hov == some idTabImported) pal.surface activePillBg hoverBg cardBorder pal.fgMuted pal.fgStrong 12

    -- Filter pills: All | RAW | Unarchived (only when wide enough to avoid toolbar overlap)
    let fltX := tabX + 230
    if mainW > 680 then
      b ← drawPill b rt.primaryFont idFilterAll fltX 13 44 26 "All"
            (st.filter == .all) (hov == some idFilterAll) 0 activePillBg hoverBg cardBorder pal.fgMuted pal.fgStrong 11
      b ← drawPill b rt.primaryFont idFilterRaw (fltX + 50) 13 50 26 "RAW"
            (st.filter == .rawOnly) (hov == some idFilterRaw) 0 activePillBg hoverBg cardBorder pal.fgMuted pal.fgStrong 11
      b ← drawPill b rt.primaryFont idFilterUnarch (fltX + 106) 13 88 26 "Unarchived"
            (st.filter == .unarchivedB2) (hov == some idFilterUnarch) 0 activePillBg hoverBg cardBorder pal.fgMuted pal.fgStrong 11

    -- Right toolbar controls: Zoom - / + , Refresh, Cmd+K
    let rx := mainX + mainW - 18
    b ← drawButton b rt.monoFont idBtnPalette (rx - 64) 13 64 26 "Cmd+K"
          (hov == some idBtnPalette) pal.surface hoverBg cardBorder pal.fgMuted 11 6
    b ← drawButton b rt.primaryFont idBtnRefresh (rx - 134) 13 64 26 "Refresh"
          (hov == some idBtnRefresh) pal.surface hoverBg cardBorder pal.fgMuted 11 6
    b ← drawButton b rt.monoFont idBtnZoomIn (rx - 166) 13 26 26 "+"
          (hov == some idBtnZoomIn) pal.surface hoverBg cardBorder pal.fgStrong 13 6
    b ← drawButton b rt.monoFont idBtnZoomOut (rx - 196) 13 26 26 "-"
          (hov == some idBtnZoomOut) pal.surface hoverBg cardBorder pal.fgStrong 13 6

    -- =======================================================================
    -- 3. SCROLLABLE JUSTIFIED PHOTO GRID
    -- =======================================================================
    let gridPad : Int := 18
    let gridX := mainX + gridPad
    let gridY := topH + 12
    let gridW := max 120 (mainW - 2 * gridPad)
    let gridH := max 100 (vh - gridY - 12)
    let visible := activeTiles st

    if visible.isEmpty then
      let emptyTitle :=
        if st.tab == .camera then "No camera card photos loaded yet"
        else "No photos match this filter"
      let emptyHint :=
        if st.tab == .camera then "Click 'Scan Camera Card' (or press S) to browse your Fujifilm X100VI over USB-C or Wi-Fi."
        else s!"Library folder: {st.photosDir}"
      b ← drawText b rt.semiboldFont 16 (gridX + 24) (gridY + 60) pal.fgStrong emptyTitle
      b ← drawText b rt.primaryFont 13 (gridX + 24) (gridY + 86) pal.fgMuted emptyHint
    else
      let placed := layoutJustifiedGrid visible st.rowHeightPx 10 gridW.toNat
      let totalContentH : Nat := placed.foldl (fun acc p => max acc (p.y + p.h + 24)) 0
      let maxScrollPx : Nat := if totalContentH > gridH.toNat then totalContentH - gridH.toNat else 0
      let limitYSub : SubPx := maxScrollPx * subPerPx
      let scrollPx : Int := (min st.scrollYSub limitYSub) / subPerPx

      scrollRegions :=
        [{ id := idGridScroll
           bounds := subRect gridX gridY gridW gridH
           limitY := limitYSub
           offsetY := min st.scrollYSub limitYSub
           hasScrollbar := limitYSub > 0 }]

      -- Clip the gallery area
      b := { b with prims := b.prims.push (.clipPush (devRect sc gridX gridY gridW gridH)) }

      for p in placed do
        let tx : Int := gridX + (p.x : Int)
        let ty : Int := gridY + (p.y : Int) - scrollPx
        let tw : Int := p.w
        let th : Int := p.h
        -- Cull offscreen tiles for instant 120fps scroll
        if ty + th >= gridY - 20 && ty <= gridY + gridH + 20 then
          let tileOpt := visible.find? (fun t => t.id == p.id)
          let tileEnt : EntityId := idTileBase + p.id
          let isSel := st.selectedIds.contains p.id
          let isHov := hov == some tileEnt

          -- Tile image or placeholder surface (`4px` photo corner radius)
          match tileOpt.bind (·.texId) with
          | some texIdx =>
            b := { b with prims := b.prims.push (.image texIdx ⟨0, 0, 0, 0⟩ (devRect sc tx ty tw th) (pxN sc pal.photoCornerPx)) }
          | none =>
            b := pushQuad b tx ty tw th pal.surfaceElevated pal.photoCornerPx 1 cardBorder

          -- Selection or hover crisp outline + Folio-consistent blue checkmark badge
          if isSel then
            b := pushQuad b tx ty tw th 0 pal.photoCornerPx 2 pal.accent
            b := pushQuad b (tx + tw - 28) (ty + 8) 20 20 pal.accent 10 1 0xFFFFFFFF
            b ← drawText b rt.semiboldFont 11 (tx + tw - 22) (ty + 22) 0xFFFFFFFF "✓"
          else if isHov then
            b := pushQuad b tx ty tw th 0 pal.photoCornerPx 1 pal.fgStrong

          -- Hit target (clipped to visible viewport)
          let hitY0 := max gridY ty
          let hitY1 := min (gridY + gridH) (ty + th)
          if hitY1 > hitY0 then
            b := pushHit b tileEnt tx hitY0 tw (hitY1 - hitY0)

          -- Badges & subtle bottom caption strip
          if let some t := tileOpt then
            let liked := isTileLiked st t
            let badge := t.badge
            if liked then
              b := pushQuad b (tx + 8) (ty + 8) 22 20 0x141414CC 10
              b ← drawText b rt.primaryFont 11 (tx + 14) (ty + 22) 0xEF7F8BFF "♥"
            if !badge.isEmpty then
              let badgeX := if liked then tx + 34 else tx + 8
              b := pushQuad b badgeX (ty + 8) 34 18 0x141414CC 5
              b ← drawText b rt.monoFont 10 (badgeX + 6) (ty + 21) pal.accent badge
            if t.archivedB2 && !isSel then
              b := pushQuad b (tx + tw - 30) (ty + 8) 22 18 0x141414CC 5
              b ← drawText b rt.monoFont 10 (tx + tw - 26) (ty + 21) pal.good "B2"

            -- Subtle caption pill at bottom-left on hover or when placeholder
            if isHov || t.texId.isNone then
              b := pushQuad b tx (ty + th - 26) tw 26 0x121313CC 0
              let maxCapChars : Nat := max 6 ((tw.toNat - 14) / 7)
              let rawCap := if t.recipeFilm.isEmpty then t.stem else s!"{t.stem} · {t.recipeFilm}"
              let cap := truncateStr rawCap maxCapChars
              b ← drawText b rt.monoFont 10 (tx + 8) (ty + th - 9) 0xF4F4F5FF cap

      b := { b with prims := b.prims.push .clipPop }

      -- Overlay scrollbar thumb when scrollable
      if limitYSub > 0 then
        let barH : Int := max 28 ((gridH * gridH) / (max 1 totalContentH : Int))
        let barY : Int := gridY + ((gridH - barH) * scrollPx) / max 1 (maxScrollPx : Int)
        b := pushQuad b (gridX + gridW + 6) barY 4 barH pal.fgSubtle 2

  | .recipes =>
    b ← drawText b rt.semiboldFont 15 (mainX + 20) 31 pal.fgStrong s!"Fujifilm MakerNote Recipes ({st.recipes.length})"
    b ← drawButton b rt.primaryFont idBtnRefresh (mainX + mainW - 86) 13 68 26 "Refresh"
          (hov == some idBtnRefresh) pal.surface hoverBg cardBorder pal.fgMuted 11 6
    let listX := mainX + 20
    let listY := topH + 16
    let listW := mainW - 40
    let listH := vh - listY - 16
    let rowH : Int := 84
    let totalH : Nat := st.recipes.length * (rowH.toNat + 10)
    let maxScrollPx : Nat := if totalH > listH.toNat then totalH - listH.toNat else 0
    let limitYSub : SubPx := maxScrollPx * subPerPx
    let scrollPx : Int := (min st.scrollYSub limitYSub) / subPerPx
    scrollRegions :=
      [{ id := idGridScroll, bounds := subRect listX listY listW listH
         limitY := limitYSub, offsetY := min st.scrollYSub limitYSub, hasScrollbar := limitYSub > 0 }]
    b := { b with prims := b.prims.push (.clipPush (devRect sc listX listY listW listH)) }
    if st.recipes.isEmpty then
      b ← drawText b rt.primaryFont 13 (listX + 8) (listY + 32) pal.fgMuted "No Fujifilm MakerNote recipes indexed yet."
    else
      let mut ry : Int := listY - scrollPx
      for rg in st.recipes do
        if ry + rowH >= listY && ry <= listY + listH then
          b := pushQuad b listX ry listW rowH pal.surface 8 1 cardBorder
          if let some tid := rg.texId then
            b := { b with prims := b.prims.push (.image tid ⟨0, 0, 0, 0⟩ (devRect sc (listX + 10) (ry + 10) 96 64) (pxN sc 4)) }
          else
            b := pushQuad b (listX + 10) (ry + 10) 96 64 pal.surfaceElevated 4
          b ← drawText b rt.semiboldFont 14 (listX + 120) (ry + 28) pal.fgStrong rg.film
          b ← drawText b rt.monoFont 11 (listX + listW - 110) (ry + 27) pal.accent s!"{rg.count} photos" "tnum"
          b ← drawText b rt.monoFont 11 (listX + 120) (ry + 50) pal.fgMuted (truncateStr rg.signature 86)
          b ← drawText b rt.monoFont 10 (listX + 120) (ry + 68) pal.fgSubtle s!"Sample: {rg.sampleStem}"
        ry := ry + rowH + 10
    b := { b with prims := b.prims.push .clipPop }

  | .backup =>
    b ← drawText b rt.semiboldFont 15 (mainX + 20) 31 pal.fgStrong "Camera Settings Backup (BLE)"
    let cx := mainX + 24
    let cy := topH + 24
    let cw := min 680 (mainW - 48)
    b := pushQuad b cx cy cw 132 pal.surface 10 1 cardBorder
    b ← drawText b rt.semiboldFont 14 (cx + 18) (cy + 28) pal.fgStrong "Fujifilm BLE Settings Snapshot (~33 KB)"
    let bleTxt :=
      if !st.bleCameraName.isEmpty then s!"Nearby camera: {st.bleCameraName} [{st.bleCameraAddr}]"
      else "Turn on Bluetooth on your X100VI (Connection Setting -> Bluetooth) to back up custom recipes & camera settings."
    b ← drawText b rt.primaryFont 12 (cx + 18) (cy + 52) pal.fgMuted (truncateStr bleTxt 84)
    b ← drawButton b rt.semiboldFont idBtnBackupRun (cx + 18) (cy + 76) 220 36 "Download Settings Backup"
          (hov == some idBtnBackupRun) primaryBtnBg primaryBtnHov 0 primaryBtnFg 13 8

    b ← drawText b rt.primaryFont 11 (cx + 4) (cy + 162) pal.fgSubtle s!"SAVED BACKUPS ({st.backups.length})"
    let mut bkY := cy + 178
    if st.backups.isEmpty then
      b ← drawText b rt.monoFont 12 (cx + 4) (bkY + 16) pal.fgMuted "No backups saved yet in ~/.local/share/fuji-bridge/backups/"
    else
      for bk in st.backups do
        b := pushQuad b cx bkY cw 44 pal.surface 8 1 cardBorder
        b ← drawText b rt.monoFont 12 (cx + 16) (bkY + 27) pal.fgStrong bk.name
        b ← drawText b rt.monoFont 11 (cx + cw - 90) (bkY + 27) pal.fgMuted (formatBytes bk.sizeBytes) "tnum"
        bkY := bkY + 52

  | .diagnostics =>
    b ← drawText b rt.semiboldFont 15 (mainX + 20) 31 pal.fgStrong "Hardware & Protocol Diagnostics"
    let dx := mainX + 20
    let dy := topH + 18
    let dw := mainW - 40
    b ← drawButton b rt.primaryFont idBtnCompareRun dx dy 190 32 "Run VirtualBody Compare"
          (hov == some idBtnCompareRun) pal.surface hoverBg cardBorder pal.fgStrong 12 7
    b ← drawButton b rt.primaryFont idBtnSpeedTest (dx + 200) dy 170 32 "Run USB Speed Test"
          (hov == some idBtnSpeedTest) pal.surface hoverBg cardBorder pal.fgStrong 12 7
    b ← drawButton b rt.primaryFont idBtnRefresh (dx + 380) dy 100 32 "Refresh"
          (hov == some idBtnRefresh) pal.surface hoverBg cardBorder pal.fgMuted 12 7

    let termY := dy + 46
    let termH := max 120 (vh - termY - 20)
    b := pushQuad b dx termY dw termH pal.surface 10 1 cardBorder
    b := { b with prims := b.prims.push (.clipPush (devRect sc dx termY dw termH)) }
    let mut ly := termY + 24
    for line in st.diagLines do
      if ly < termY + termH - 8 then
        let col :=
          if line.startsWith "OK" || line.startsWith "USB" then pal.good
          else if line.startsWith "ERR" || line.startsWith "FAIL" then pal.bad
          else pal.fg
        b ← drawText b rt.monoFont 12 (dx + 16) ly col (truncateStr line 110)
      ly := ly + 20
    b := { b with prims := b.prims.push .clipPop }

  -- =========================================================================
  -- 4. FULL-SCREEN PHOTO LIGHTBOX VIEWER + RECIPE/EXIF INSPECTOR OVERLAY
  -- =========================================================================
  if let some vid := st.viewerTileId then
    let tiles := activeTiles st
    let curTile := tiles.find? (fun t => t.id == vid)
    -- Backdrop
    b := pushQuad b 0 0 vw vh 0x0A0A0BF0 0
    let inspW : Int := if st.inspectorOpen then min 330 (vw / 3) else 0
    let stageW := max 200 (vw - inspW)

    -- Viewer top bar
    b := pushRRect b 0 0 stageW 50 0x121313E6 0 0 1 0 0x262626FF
    let curLiked := match curTile with
      | some t => isTileLiked st t
      | none => false
    let vTitle := match curTile with
      | some t => s!"{t.stem}  ·  {if t.hasRaw && t.hasJpeg then "JPEG + RAF" else if t.hasRaw then "RAF" else "JPEG"}"
      | none => "Photo Viewer"
    b ← drawText b rt.semiboldFont 14 20 31 0xF4F4F5FF vTitle
    b ← drawButton b rt.primaryFont idViewerLike (stageW - 346) 11 86 28
          (if curLiked then "★ Folio" else "☆ Like (F)")
          (hov == some idViewerLike)
          (if curLiked then 0x2A2312FF else 0x1E1E20FF)
          (if curLiked then 0x3A3018FF else 0x2C2C2EFF)
          (if curLiked then 0xD9B23AFF else 0x333336FF)
          (if curLiked then 0xD9B23AFF else 0xF4F4F5FF) 11 6
    b ← drawButton b rt.monoFont idViewerPrev (stageW - 252) 11 42 28 "<-"
          (hov == some idViewerPrev) 0x1E1E20FF 0x2C2C2EFF 0x333336FF 0xF4F4F5FF 12 6
    b ← drawButton b rt.monoFont idViewerNext (stageW - 204) 11 42 28 "->"
          (hov == some idViewerNext) 0x1E1E20FF 0x2C2C2EFF 0x333336FF 0xF4F4F5FF 12 6
    b ← drawButton b rt.primaryFont idViewerInspector (stageW - 154) 11 82 28 (if st.inspectorOpen then "Hide Info" else "Info (I)")
          (hov == some idViewerInspector) 0x1E1E20FF 0x2C2C2EFF 0x333336FF 0xF4F4F5FF 11 6
    b ← drawButton b rt.primaryFont idViewerClose (stageW - 66) 11 54 28 "Esc"
          (hov == some idViewerClose) 0x2A1A13FF 0x3C2218FF 0xE05D5DFF 0xF4F4F5FF 11 6

    -- Compute aspect-correct centered image box
    let padV : Int := 28
    let availW := max 100 (stageW - 2 * padV)
    let availH := max 100 (vh - 50 - 2 * padV)
    let texToUse := st.viewerTexId.orElse (fun _ => curTile.bind (·.texId))
    let (imgNatW, imgNatH) : Nat × Nat :=
      match texToUse.bind (fun idx => b.ac.images[idx]?) with
      | some im => (max 1 im.width, max 1 im.height)
      | none => match curTile with
        | some t => (max 1 t.widthPx, max 1 t.heightPx)
        | none => (3, 2)
    let fitByW_H : Int := (availW * (imgNatH : Int)) / (imgNatW : Int)
    let (drawW, drawH) :=
      if fitByW_H <= availH then (availW, max 40 fitByW_H)
      else (max 40 ((availH * (imgNatW : Int)) / (imgNatH : Int)), availH)
    let imgX := (stageW - drawW) / 2
    let imgY := 50 + padV + (availH - drawH) / 2
    match texToUse with
    | some tid =>
      b := { b with prims := b.prims.push (.image tid ⟨0, 0, 0, 0⟩ (devRect sc imgX imgY drawW drawH) (pxN sc 4)) }
    | none =>
      b := pushQuad b imgX imgY drawW drawH 0x1A1918FF 4 1 0x262626FF
      b ← drawText b rt.monoFont 13 (imgX + 20) (imgY + drawH / 2) 0x8E8E93FF "Loading full-resolution preview..."

    -- Right-side Recipe & EXIF Inspector
    if inspW > 0 then
      let ix := stageW
      b := pushRRect b ix 0 inspW vh 0x161618FF 0 0 0 1 0x262626FF
      b ← drawText b rt.primaryFont 10 (ix + 18) 28 0x8E8E93FF "FUJIFILM RECIPE"
      let mut ry : Int := 52
      if st.viewerRecipeRows.isEmpty then
        let fallbackFilm := curTile.map (·.recipeFilm) |>.getD ""
        b ← drawText b rt.monoFont 12 (ix + 18) ry 0xF4F4F5FF
              (if fallbackFilm.isEmpty then "Loading MakerNote..." else fallbackFilm)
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
          b ← drawText b rt.monoFont 11 (ix + 18) ry 0xD8D8D7FF s!"Size: {formatBytes t.sizeBytes}"
      else
        for (k, v) in st.viewerExifRows do
          if ry < vh - 20 then
            b ← drawText b rt.primaryFont 11 (ix + 18) ry 0x8E8E93FF k
            b ← drawText b rt.monoFont 11 (ix + 132) ry 0xD8D8D7FF (truncateStr v 24)
            ry := ry + 22

  -- =========================================================================
  -- 5. CMD+K COMMAND PALETTE OVERLAY
  -- =========================================================================
  if st.paletteOpen then
    b := pushQuad b 0 0 vw vh 0x00000088 0
    b := pushHit b idPaletteBackdrop 0 0 vw vh
    let pw : Int := min 520 (vw - 64)
    let ph : Int := min 460 (vh - 80)
    let px0 := (vw - pw) / 2
    let py0 := max 48 ((vh - ph) / 3)
    b := pushQuad b px0 py0 pw ph pal.surface 12 1 cardBorder
    b ← drawText b rt.semiboldFont 13 (px0 + 18) (py0 + 28) pal.fgStrong "Command Palette"
    b ← drawText b rt.monoFont 11 (px0 + pw - 68) (py0 + 28) pal.fgSubtle "Esc"
    b := pushQuad b px0 (py0 + 42) pw 1 cardBorder
    let mut ay := py0 + 50
    let mut idx := 0
    for (label, shortcut) in paletteActions do
      if ay + 30 < py0 + ph then
        let aid := idPaletteActionBase + idx
        let isHov := hov == some aid
        if isHov then
          b := pushQuad b (px0 + 10) ay (pw - 20) 30 hoverBg 6
        b := pushHit b aid (px0 + 10) ay (pw - 20) 30
        b ← drawText b rt.primaryFont 13 (px0 + 20) (ay + 20) pal.fgStrong label
        b ← drawText b rt.monoFont 11 (px0 + pw - 74) (ay + 20) pal.fgSubtle shortcut
        ay := ay + 32
      idx := idx + 1

  return ((b.ac, pal.bg, b.prims, b.hits.toList, b.focus.toList), scrollRegions)

end FujiDesktop.Ui
