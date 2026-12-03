/-!
# FujiDesktop.Theme — Orb Obsidian (Dark) + Quiet Ink Paper (Light) palette tokens (`0` FFI)

Aligned pixel-for-pixel with `Th0rgal/orb`, `Th0rgal/omarchnix` (`starship-subtle` /
`starship-subtle-light`), and the Quiet Ink photography aesthetic of `fuji-bridge` v1.
-/
namespace FujiDesktop

abbrev Color := UInt32 -- 0xRRGGBBAA

inductive ThemeMode where
  | dark
  | light
  deriving DecidableEq, Repr, Inhabited

structure Palette where
  bg : Color
  bgSidebar : Color
  surface : Color
  surfaceElevated : Color
  border : Color
  fgStrong : Color
  fg : Color
  fgMuted : Color
  fgSubtle : Color
  good : Color
  bad : Color
  badWash : Color
  accent : Color
  amber : Color
  sidebarOpacityPct : Nat
  photoCornerPx : Nat
  deriving DecidableEq, Repr, Inhabited

def palette : ThemeMode → Palette
  | .dark =>
    { bg := 0x141414FF
      bgSidebar := 0x121313C2
      surface := 0x1A1918FF
      surfaceElevated := 0x212121FF
      border := 0xFFFFFF14
      fgStrong := 0xE6E6E5FF
      fg := 0xD8D8D7FF
      fgMuted := 0x9A9A98FF
      fgSubtle := 0x6C6C6BFF
      good := 0x199E70FF
      bad := 0xE05D5DFF
      badWash := 0x2A1A13FF
      accent := 0x86AEE4FF
      amber := 0xD9B23AFF
      sidebarOpacityPct := 76
      photoCornerPx := 6 }
  | .light =>
    { bg := 0xFBFAF6FF
      bgSidebar := 0xF6F6F4B8
      surface := 0xF3F1EBFF
      surfaceElevated := 0xE9E5DBFF
      border := 0xE0DFD9FF
      fgStrong := 0x171614FF
      fg := 0x26231EFF
      fgMuted := 0x5C574DFF
      fgSubtle := 0x8A8478FF
      good := 0x10855BFF
      bad := 0xCC3B3BFF
      badWash := 0xFCEFE8FF
      accent := 0x2D6FD1FF
      amber := 0xC98500FF
      sidebarOpacityPct := 72
      photoCornerPx := 6 }

structure FontStack where
  uiSans : String := "IBM Plex Sans"
  metricsMono : String := "Lilex"
  editorialSerif : String := "IBM Plex Serif"
  deriving DecidableEq, Repr, Inhabited

def defaultFonts : FontStack := {}

end FujiDesktop
