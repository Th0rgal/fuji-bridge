import FujiDesktop.State
import LeanUI.Kit.Media
/-!
# FujiDesktop.GridLayout — Pure Lean 4 justified photo-row layout kernel (`0` FFI)

Places photos into horizontal rows with fixed `gapPx` and preserved aspect ratios, matching
the Quiet Ink / Fuji Bridge gallery geometry while remaining kernel-verifiable.
-/
namespace FujiDesktop

structure PlacedTile where
  id : Nat
  x : Nat
  y : Nat
  w : Nat
  h : Nat
  deriving DecidableEq, Repr, Inhabited

/-- Scale a tile's width for a given `targetH`, ensuring width is at least `1` px and never exceeds `maxW`. -/
def scaledTileWidth (tile : PhotoTile) (targetH maxW : Nat) : Nat :=
  let safeH := max 1 tile.heightPx
  let safeW := max 1 tile.widthPx
  let raw := (safeW * max 1 targetH) / safeH
  let w1 := max 1 raw
  min w1 (max 1 maxW)

/-- Lay out a single horizontal row starting at `(0, y)` with `gap` pixels between adjacent tiles,
strictly capping each tile so `x + w <= containerW`. -/
def layoutRow (tiles : List PhotoTile) (y targetH gap containerW : Nat) : List PlacedTile :=
  let rec go (rem : List PhotoTile) (cursorX : Nat) : List PlacedTile :=
    match rem with
    | [] => []
    | t :: ts =>
      if cursorX >= containerW then
        []
      else
        let avail := containerW - cursorX
        let w := min (scaledTileWidth t targetH containerW) avail
        if w == 0 then
          []
        else
          let placed : PlacedTile := { id := t.id, x := cursorX, y := y, w := w, h := max 1 targetH }
          let nextX := cursorX + w + gap
          placed :: go ts nextX
  go tiles 0

/-- Partition tiles into justified rows that fit within `containerW` without horizontal overflow. -/
def layoutJustifiedGrid (tiles : List PhotoTile) (targetH gap containerW : Nat) : List PlacedTile :=
  let rec go (rem : List PhotoTile) (curY curX : Nat) (acc : List PlacedTile) : List PlacedTile :=
    match rem with
    | [] => acc.reverse
    | t :: ts =>
      let w0 := scaledTileWidth t targetH containerW
      let w := min w0 (max 1 containerW)
      let fitsOnLine := curX == 0 || (curX + gap + w <= containerW)
      let (nx, ny) :=
        if fitsOnLine then
          (if curX == 0 then 0 else curX + gap, curY)
        else
          (0, curY + max 1 targetH + gap)
      let placed : PlacedTile := { id := t.id, x := nx, y := ny, w := w, h := max 1 targetH }
      go ts ny (nx + w) (placed :: acc)
  if containerW == 0 then []
  else go tiles 0 0 []

/-- Tile bottoms (`y + h`) for `LeanUI.Kit.Media.firstVisibleByBottom`. -/
def tileBottoms (tiles : Array PlacedTile) : Array Int :=
  tiles.map fun p => (p.y : Int) + (p.h : Int)

/-- O(log N) lower bound for the first visible tile in a `y`-monotone `PlacedTile` array.
Shared with Folio via `LeanUI.Kit.Media.firstVisibleByBottom` (Wave R1). -/
def firstVisibleTileIdx (tiles : Array PlacedTile) (minBottomY : Int) : Nat :=
  LeanUI.Kit.Media.firstVisibleByBottom (tileBottoms tiles) minBottomY

end FujiDesktop
