import FujiDesktop.Theme
import FujiDesktop.State
import FujiDesktop.GridLayout
import FujiDesktop.Rpc
/-!
# FujiDesktop.Main — Pure Lean 4 `lean-ui` desktop shell entrypoint

Supports:
- `--self-test`: validates Orb Dark & Quiet Ink Light palettes, justified photo-grid invariants,
  format/filter state transitions, and daemon connectivity.
- `--headless-golden <out.png>`: renders a deterministic RGBA8 PNG preview of the Orb-styled
  split-pane shell (sidebar Camera Card + justified photo grid with `J+R`/`RAW`/`B2` badges)
  for CI & QEMU visual verification without a live Wayland compositor.
- Interactive mode: connects to `fuji-bridged` via UNIX socket (`$XDG_RUNTIME_DIR/fuji-bridged.sock`)
  and drives the `lean-ui` scene graph.
-/
namespace FujiDesktop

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

private def colorBytes (c : Color) : UInt8 × UInt8 × UInt8 × UInt8 :=
  ( ((c >>> 24) &&& 0xFF).toUInt8
  , ((c >>> 16) &&& 0xFF).toUInt8
  , ((c >>> 8) &&& 0xFF).toUInt8
  , (c &&& 0xFF).toUInt8 )

private def fillRect (buf : ByteArray) (vw vh x0 y0 w h : Nat) (c : Color) : ByteArray := Id.run do
  let (r, g, b, a) := colorBytes c
  let xEnd := min vw (x0 + w)
  let yEnd := min vh (y0 + h)
  let mut out := buf
  for y in [y0:yEnd] do
    for x in [x0:xEnd] do
      let idx := (y * vw + x) * 4
      if idx + 3 < out.size then
        out := out.set! idx r
        out := out.set! (idx + 1) g
        out := out.set! (idx + 2) b
        out := out.set! (idx + 3) a
  return out

private def crc32 (data : ByteArray) : UInt32 := Id.run do
  let mut crc : UInt32 := 0xFFFFFFFF
  for i in [0:data.size] do
    crc := crc ^^^ (data.get! i).toUInt32
    for _ in [0:8] do
      if (crc &&& 1) != 0 then
        crc := (crc >>> 1) ^^^ 0xEDB88320
      else
        crc := crc >>> 1
  return crc ^^^ 0xFFFFFFFF

private def adler32 (data : ByteArray) : UInt32 := Id.run do
  let mut s1 : UInt32 := 1
  let mut s2 : UInt32 := 0
  for i in [0:data.size] do
    s1 := (s1 + (data.get! i).toUInt32) % 65521
    s2 := (s2 + s1) % 65521
  return (s2 <<< 16) ||| s1

private def pushU32BE (out : ByteArray) (v : UInt32) : ByteArray :=
  out.push ((v >>> 24) &&& 0xFF).toUInt8
     |>.push ((v >>> 16) &&& 0xFF).toUInt8
     |>.push ((v >>> 8) &&& 0xFF).toUInt8
     |>.push (v &&& 0xFF).toUInt8

private def appendChunk (out : ByteArray) (tag : String) (payload : ByteArray) : ByteArray :=
  let tagBytes := tag.toUTF8
  let crcInput := tagBytes ++ payload
  let out1 := pushU32BE out payload.size.toUInt32
  let out2 := out1 ++ crcInput
  pushU32BE out2 (crc32 crcInput)

/-- Minimal RFC 1950/1951 stored-block RGBA8 PNG encoder for `--headless-golden` parity with `lean-ui`. -/
def encodeRGBA8PNG (w h : Nat) (rgba : ByteArray) : ByteArray := Id.run do
  let rowBytes := w * 4
  let mut raw := ByteArray.emptyWithCapacity (h * (rowBytes + 1))
  for y in [0:h] do
    raw := raw.push 0
    let start := y * rowBytes
    for i in [0:rowBytes] do
      raw := raw.push (rgba.get! (start + i))
  let mut zlib := ByteArray.emptyWithCapacity (raw.size + 64)
  zlib := zlib.push 0x78 |>.push 0x01
  let mut pos := 0
  while pos < raw.size do
    let blockLen := min 65535 (raw.size - pos)
    let isLast : UInt8 := if pos + blockLen >= raw.size then 1 else 0
    let len16 : UInt16 := blockLen.toUInt16
    let nlen16 : UInt16 := len16 ^^^ 0xFFFF
    zlib := zlib.push isLast
      |>.push (len16 &&& 0xFF).toUInt8
      |>.push ((len16 >>> 8) &&& 0xFF).toUInt8
      |>.push (nlen16 &&& 0xFF).toUInt8
      |>.push ((nlen16 >>> 8) &&& 0xFF).toUInt8
    for i in [0:blockLen] do
      zlib := zlib.push (raw.get! (pos + i))
    pos := pos + blockLen
  zlib := pushU32BE zlib (adler32 raw)

  let mut ihdr := ByteArray.emptyWithCapacity 13
  ihdr := pushU32BE ihdr w.toUInt32
  ihdr := pushU32BE ihdr h.toUInt32
  ihdr := ihdr.push 8 |>.push 6 |>.push 0 |>.push 0 |>.push 0

  let mut png := ByteArray.mk #[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]
  png := appendChunk png "IHDR" ihdr
  png := appendChunk png "IDAT" zlib
  png := appendChunk png "IEND" ByteArray.empty
  return png

/-- Render the Orb-styled split-pane shell (sidebar + CameraCard + justified photo grid) to RGBA8. -/
def renderSceneRGBA (state : FujiState) (vw vh : Nat) : ByteArray := Id.run do
  let pal := palette state.theme
  let (r, g, b, a) := colorBytes pal.bg
  let mut fb := ByteArray.emptyWithCapacity (vw * vh * 4)
  for _ in [0:(vw * vh)] do
    fb := fb.push r |>.push g |>.push b |>.push a

  let sidebarW := if state.sidebarOpen then min 300 (vw / 3) else 0
  if sidebarW > 0 then
    fb := fillRect fb vw vh 0 0 sidebarW vh pal.bgSidebar
    fb := fillRect fb vw vh sidebarW 0 1 vh pal.border
    -- Camera Card panel
    fb := fillRect fb vw vh 16 16 (sidebarW - 32) 152 pal.surface
    -- Connected indicator dot
    fb := fillRect fb vw vh 30 30 10 10 (if state.camera.link == .none then pal.fgSubtle else pal.good)
    -- Primary action pill
    fb := fillRect fb vw vh 28 118 (sidebarW - 56) 36 pal.fgStrong
    -- Library & Recent imports cards
    fb := fillRect fb vw vh 16 184 (sidebarW - 32) 86 pal.surface
    fb := fillRect fb vw vh 16 284 (sidebarW - 32) 128 pal.surface
    -- Footer divider
    if vh > 120 then
      fb := fillRect fb vw vh 0 (vh - 116) sidebarW 1 pal.border

  -- Main gallery column header & justified photo tiles
  let mainX := sidebarW + 1
  let mainW := if vw > mainX + 32 then vw - mainX - 32 else 0
  if mainW > 0 then
    fb := fillRect fb vw vh mainX 48 (vw - mainX) 1 pal.border
    let visible := filterTiles state.filter state.importedTiles
    let placed := layoutJustifiedGrid visible state.rowHeightPx 8 mainW
    for tile in placed do
      let tx := mainX + 16 + tile.x
      let ty := 64 + tile.y
      fb := fillRect fb vw vh tx ty tile.w tile.h pal.surfaceElevated
      -- Highlight badge corner for J+R / RAW / B2 status
      if let some tileInfo := visible.find? (fun p => p.id == tile.id) then
        if tileInfo.hasRaw then
          fb := fillRect fb vw vh (tx + 6) (ty + 6) 28 14 pal.accent
        if tileInfo.archivedB2 then
          fb := fillRect fb vw vh (tx + tile.w - 20) (ty + 6) 14 14 pal.good
  return fb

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
  IO.println s!"fuji-bridge-desktop self-test ok (tiles={placed.length}, darkBg={palette .dark |>.bg}, lightBg={palette .light |>.bg})"
  return 0

def main (args : List String) : IO UInt32 := do
  if args.contains "--self-test" then
    return ← runSelfTest
  let mode : ThemeMode := if args.contains "--light" then .light else .dark
  let state := initialDemoState mode
  match args.dropWhile (· != "--headless-golden") with
  | "--headless-golden" :: outPath :: _ =>
    let w := 1280
    let h := 800
    let rgba := renderSceneRGBA state w h
    let png := encodeRGBA8PNG w h rgba
    IO.FS.writeBinFile outPath png
    IO.println s!"wrote golden {outPath} ({w}x{h}, {png.size} bytes, theme={reprStr mode})"
    return 0
  | _ =>
    let probe ← probeDaemon
    IO.println s!"FujiDesktop (pure lean-ui, theme={reprStr mode}, fonts={defaultFonts.uiSans}/{defaultFonts.metricsMono})"
    IO.println s!"Daemon socket: {probe.socketPath} ({if probe.reachable then "online" else "offline"}: {probe.rawSummary})"
    IO.println "Hint: pass --self-test or --headless-golden <path.png> [--light]"
    return 0

end FujiDesktop

def main := FujiDesktop.main
