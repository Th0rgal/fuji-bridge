import FujiDesktop.Theme
import FujiDesktop.State
import FujiDesktop.GridLayout
import LeanUI.Spec.SelectionSpec
/-!
# FujiDesktop.Spec — Kernel-checked UI contracts (`0 sorryAx`, `0 native_decide`)

Spec Card:
- Intent: Guarantee zoom clamping, modal `Esc` confinement, justified-row bounds/non-overlap,
  and subset preservation for library filters (`rawOnly`, `unarchivedB2`).
- Proved: `clampRowHeight_bounds`, `reduce_zoom_bounds`, `escape_closes_palette_first`,
  `filterTiles_subset`, `layoutRow_within_bounds`, `layoutRow_non_overlapping`.
- Unchecked / TCB: Daemon JSON-RPC transport and OS Wayland/Vulkan presentation.
-/
namespace FujiDesktop.Spec

theorem clampRowHeight_bounds (h : Nat) :
    minRowHeightPx ≤ clampRowHeight h ∧ clampRowHeight h ≤ maxRowHeightPx := by
  unfold clampRowHeight minRowHeightPx maxRowHeightPx
  split
  · omega
  · split <;> omega

theorem reduce_zoom_bounds (s : FujiState) (delta : Int) :
    minRowHeightPx ≤ (reduce s (.zoomBy delta)).rowHeightPx ∧
    (reduce s (.zoomBy delta)).rowHeightPx ≤ maxRowHeightPx := by
  simp only [reduce]
  exact clampRowHeight_bounds _

theorem escape_closes_palette_first (s : FujiState)
    (hc : s.kitContextMenu = none) (h : s.paletteOpen = true) :
    (reduce s .escape).paletteOpen = false ∧
    (reduce s .escape).viewerTileId = s.viewerTileId ∧
    (reduce s .escape).selectedIds = s.selectedIds := by
  simp [reduce, hc, h]

theorem escape_closes_viewer_when_palette_closed (s : FujiState)
    (hc : s.kitContextMenu = none) (hp : s.paletteOpen = false) (hkp : s.kitPalette.isOpen = false)
    (hv : s.viewerTileId.isSome = true) :
    (reduce s .escape).viewerTileId = none ∧
    (reduce s .escape).selectedIds = s.selectedIds := by
  simp [reduce, hc, hp, hkp, hv]

theorem rangeSelect_includes_both_endpoints (s : FujiState) (anc target : Nat)
    (hanc : s.selection.anchor = some anc)
    (hmemA : anc ∈ (activeTiles s).map (·.id))
    (hmemT : target ∈ (activeTiles s).map (·.id)) :
    anc ∈ (reduce s (.rangeSelect target)).selectedIds ∧
    target ∈ (reduce s (.rangeSelect target)).selectedIds := by
  have hsel : (reduce s (.rangeSelect target)).selectedIds =
      (s.selection.shiftClick ((activeTiles s).map (·.id)) target).selected := rfl
  rw [hsel]
  generalize (activeTiles s).map (·.id) = order at hmemA hmemT ⊢
  exact LeanUI.Kit.SelectionSpec.shiftClick_includes_both s.selection order anc target hanc hmemA hmemT

theorem filterTiles_subset (flt : LibraryFilter) (tiles : List PhotoTile) (t : PhotoTile)
    (hmem : t ∈ filterTiles flt tiles) : t ∈ tiles := by
  cases flt with
  | all => exact hmem
  | rawOnly =>
    simp [filterTiles] at hmem
    exact hmem.1
  | unarchivedB2 =>
    simp [filterTiles] at hmem
    exact hmem.1

private theorem layoutRow_go_bounds (tiles : List PhotoTile) (y targetH gap containerW cursorX : Nat) :
    ∀ p ∈ layoutRow.go y targetH gap containerW tiles cursorX,
      cursorX ≤ p.x ∧ p.x + p.w ≤ containerW ∧ 1 ≤ p.w ∧ 1 ≤ p.h := by
  induction tiles generalizing cursorX with
  | nil =>
    intro p hp
    simp [layoutRow.go] at hp
  | cons t ts ih =>
    intro p hp
    unfold layoutRow.go at hp
    split at hp
    · simp at hp
    · dsimp only at hp
      split at hp
      · simp at hp
      · rename_i hlt hw
        simp only [beq_iff_eq] at hw
        simp only [List.mem_cons] at hp
        rcases hp with rfl | htail
        · dsimp only
          refine ⟨Nat.le_refl _, ?_, ?_, ?_⟩ <;> omega
        · have hrec := ih (cursorX + min (scaledTileWidth t targetH containerW) (containerW - cursorX) + gap) p htail
          refine ⟨?_, hrec.2.1, hrec.2.2.1, hrec.2.2.2⟩
          omega

theorem layoutRow_within_bounds (tiles : List PhotoTile) (y targetH gap containerW : Nat) :
    ∀ p ∈ layoutRow tiles y targetH gap containerW,
      p.x + p.w ≤ containerW ∧ 1 ≤ p.w ∧ 1 ≤ p.h := by
  intro p hp
  have h := layoutRow_go_bounds tiles y targetH gap containerW 0 p hp
  exact ⟨h.2.1, h.2.2.1, h.2.2.2⟩

private theorem layoutRow_go_ordered (tiles : List PhotoTile) (y targetH gap containerW cursorX : Nat) :
    (layoutRow.go y targetH gap containerW tiles cursorX).Pairwise (fun a b => a.x + a.w + gap ≤ b.x) := by
  induction tiles generalizing cursorX with
  | nil => simp [layoutRow.go]
  | cons t ts ih =>
    unfold layoutRow.go
    split
    · exact List.Pairwise.nil
    · dsimp only
      split
      · exact List.Pairwise.nil
      · refine List.Pairwise.cons ?_ (ih _)
        intro b hb
        have h := layoutRow_go_bounds ts y targetH gap containerW _ b hb
        exact h.1

theorem layoutRow_non_overlapping (tiles : List PhotoTile) (y targetH gap containerW : Nat) :
    (layoutRow tiles y targetH gap containerW).Pairwise (fun a b => a.x + a.w ≤ b.x) := by
  refine (layoutRow_go_ordered tiles y targetH gap containerW 0).imp ?_
  intro a b hab
  omega

theorem firstVisibleTileIdxAux_le_hi (tiles : Array PlacedTile) (minBottomY : Int)
    (lo hi : Nat) (h : lo ≤ hi) :
    firstVisibleTileIdxAux tiles minBottomY lo hi ≤ hi := by
  unfold firstVisibleTileIdxAux
  split
  · next hlt =>
    dsimp only
    split
    · exact firstVisibleTileIdxAux_le_hi tiles minBottomY _ hi (by omega)
    · have := firstVisibleTileIdxAux_le_hi tiles minBottomY lo (lo + (hi - lo) / 2) (by omega)
      omega
  · exact h
termination_by hi - lo
decreasing_by all_goals omega

/-- Binary search for the first visible tile never exceeds `tiles.size`. -/
theorem firstVisibleTileIdx_le_size (tiles : Array PlacedTile) (minBottomY : Int) :
    firstVisibleTileIdx tiles minBottomY ≤ tiles.size :=
  firstVisibleTileIdxAux_le_hi tiles minBottomY 0 tiles.size (Nat.zero_le _)

/-- Toggling Auto-Sync twice restores the exact state. -/
theorem toggleAutoSync_involution (s : FujiState) :
    reduce (reduce s .toggleAutoSync) .toggleAutoSync = s := by
  cases s with
  | mk _ _ _ _ _ _ _ _ _ _ _ _ _ _ _ _ _ _ _ _ _ _ _ _ _ _ _ _ _ _ _ _ _ _ _ _ _ _ _ _ _ _ _ _ _ =>
    simp [reduce]

/-- Negative mutant witness: an unclamped zoom `h + 1000` violates `<= maxRowHeightPx`. -/
theorem mutant_unclamped_zoom_violates_bound :
    ∃ h : Nat, h + 1000 > maxRowHeightPx := ⟨0, by decide⟩

end FujiDesktop.Spec
