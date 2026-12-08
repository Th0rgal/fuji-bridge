import LeanUI.Kit.Theme
/-!
# FujiDesktop.Theme — `LeanUI.Kit.Theme` Operational + `#0B0B0C` Darkroom tokens (`0` FFI)

Migrated onto `Th0rgal/lean-ui`:
- Frosted sidebar alpha locked to `ui-style`: `78%` (`0x121313C7`) Dark / `86%` (`0xF6F6F4DB`) Light.
- Canonical 3-font triad: `IBM Plex Sans` (UI), `Michelangelus` (editorial serif, replacing `"IBM Plex Serif"`),
  and `Lilex` (`tnum` tabular metrics).
-/
namespace FujiDesktop

abbrev Color := LeanUI.Color -- 0xRRGGBBAA
abbrev ThemeMode := LeanUI.Kit.Theme.ThemeMode

structure Palette where
  bg : Color
  bgSidebar : Color
  surface : Color
  surfaceElevated : Color
  darkroom : Color
  border : Color
  borderSoft : Color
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

def kitTheme (mode : ThemeMode) (frosted : Bool := true) : LeanUI.Theme :=
  LeanUI.Kit.Theme.resolveTheme .operational mode frosted

def darkroomKitTheme : LeanUI.Theme :=
  LeanUI.Kit.Theme.resolveTheme .darkroom .dark false

def palette (mode : ThemeMode) : Palette :=
  let t := kitTheme mode true
  let p := t.palette
  match mode with
  | .dark =>
    { bg := p.canvas               -- 0x141414FF
      bgSidebar := p.sidebar       -- 0x121313C7 (78% frosted)
      surface := p.surface
      surfaceElevated := p.elevatedSurface
      darkroom := LeanUI.Kit.Theme.darkroomPalette.canvas
      border := p.border           -- 0x2C2C2CFF
      borderSoft := p.borderSubtle
      fgStrong := p.textStrong
      fg := p.textPrimary
      fgMuted := p.textMuted
      fgSubtle := p.textFaint
      good := p.success            -- 0x199E70FF
      bad := p.danger
      badWash := 0x2A1A13FF
      accent := p.accent           -- 0x86AEE4FF
      amber := 0xD9B23AFF
      sidebarOpacityPct := 78
      photoCornerPx := 6 }
  | .light =>
    { bg := p.canvas               -- 0xFFFFFFFF
      bgSidebar := p.sidebar       -- 0xF6F6F4DB (86% frosted!)
      surface := p.surface
      surfaceElevated := p.elevatedSurface
      darkroom := LeanUI.Kit.Theme.darkroomPalette.canvas
      border := p.border           -- 0xE0DFD9FF
      borderSoft := p.borderSubtle
      fgStrong := p.textStrong
      fg := p.textPrimary
      fgMuted := p.textMuted
      fgSubtle := p.textFaint
      good := p.success            -- 0x1E7A45FF
      bad := p.danger
      badWash := 0xFCEFE8FF
      accent := p.accent           -- 0x2F6BD8FF
      amber := 0x876A0AFF
      sidebarOpacityPct := 86
      photoCornerPx := 6 }

structure FontStack where
  uiSans : String := LeanUI.Kit.Theme.canonicalFonts.uiSans
  metricsMono : String := LeanUI.Kit.Theme.canonicalFonts.metricsMono
  editorialSerif : String := LeanUI.Kit.Theme.canonicalFonts.editorialSerif -- "Michelangelus"
  deriving DecidableEq, Repr, Inhabited

def defaultFonts : FontStack := {}

end FujiDesktop
