# Interaction Polish & Feedback — Design

**Date:** 2026-08-23
**Scope:** Implement the "P — Interaction Polish & Feedback" items from `docs/design-review.md` that remain outstanding: auto-save confirmation in the task modal (P1), an explicit add-task button (P4), consistent always-visible drag handles with SVG icons (P6/P7), and a pencil affordance teaching the milestone inline-edit gesture (P8).
**Stack assumption:** Rust/Axum/SQLite backend, React 19/Vite CSR frontend (see `docs/deployment-brief.md`). This feature set is frontend-only — no backend or schema changes.

---

## 1. Goals

- Every field in the task modal gives the user a clear, transient confirmation that their edit actually saved.
- The add-task row has a discoverable, explicit submit affordance instead of relying solely on Enter.
- Drag handles (milestones and tasks) are visually consistent with each other, always visible at muted opacity, and use a proper SVG grip icon instead of a Braille-pattern glyph.
- The milestone-section collapse control uses an animated SVG chevron instead of `▶`/`▼` text glyphs.
- The milestone inline-edit gesture (click name to edit in place) is visually taught via a pencil affordance, distinguishing it from the task title's click-to-open-modal gesture — and this affordance works identically on touch and desktop, since the app has no existing hover-only/touch-aware split to lean on.

## Non-goals

- **P2 (explicit × close button on task modal), P3 (in-modal delete confirmation replacing `window.confirm`), P5 (milestone name `hover:underline` affordance)** — all three are already implemented in `TaskDetailModal.tsx` and `InlineEdit.tsx`. Confirmed by reading the current source; no work needed.
- **P9 (N key to focus a new-task input)** — dropped from this feature set. In grouped-by-milestone view there are multiple "Add a task…" inputs (one per milestone, one for "no milestone"), and there's no unambiguous target for a global shortcut to focus. Given it's a LOW-priority item, resolving that ambiguity isn't worth doing right now.
- **Any K, V, T, A, F catalog items** — out of scope; this feature set is P-only.
- **Persisting/animating the flash beyond a simple CSS transition** — no toast library, no queued notification stack. One field flashing at a time is fine; concurrent flashes on different fields are independent and don't need to be coordinated.

---

## 2. P1 — Auto-save confirmation (per-field border flash)

`TaskDetailModal.tsx` gains a small local flash mechanism:

- `const [flashing, setFlashing] = useState<Set<string>>(new Set())`, plus a `useRef<Map<string, ReturnType<typeof setTimeout>>>` to track per-field timeout handles (so a second rapid edit to the same field resets its timer instead of stacking).
- A `commit(field: string, updater: () => Promise<void>)` helper: calls `await updater()`, and only on success adds `field` to `flashing` and schedules its removal after ~900ms. If `updater()` throws (409 conflict), the function propagates the rejection and no flash fires — the existing `conflictMessage` banner in `Project.tsx` already surfaces that failure path, so P1 only owns the success case.
- Every existing call site that invokes `updateTask`, `assignUser`, or `unassignUser` directly (title `onBlur`, description `onBlur`, status/priority/due-date/milestone `onChange`, assignee add/remove) is routed through `commit(...)`.
- Each field's className conditionally includes `border-success ring-1 ring-success` when `flashing.has(field)`, falling back to the current `border-border`, with `transition-colors duration-700` on the element so the removal reads as a fade rather than a hard cut. The assignees section flashes its container (the chip list) rather than an individual input, since add/remove there isn't a single bordered control.

No new dependencies. No change to `ProjectContext`'s `updateTask`/`assignUser`/`unassignUser` signatures — this is purely local UI state layered on top of the existing calls.

## 3. P4 — Explicit add-task button

`AddTaskRow` in `ListView.tsx` changes from a bare input inside a form to an input plus a submit button, matching the existing `AddMilestoneButton` pattern:

```tsx
<form onSubmit={handleSubmit} className="flex items-center gap-2 px-4 py-2">
  <input
    type="text"
    placeholder="Add a task…"
    value={value}
    onChange={e => setValue(e.target.value)}
    className="flex-1 bg-transparent text-sm text-muted placeholder:text-border-strong focus:outline-none"
  />
  <button
    type="submit"
    disabled={!value.trim()}
    className="text-muted hover:text-accent-muted text-sm disabled:opacity-40 disabled:hover:text-muted"
  >
    + Add
  </button>
</form>
```

`handleSubmit` is unchanged — the button is additive (Enter still submits the form as it does today), and it's disabled whenever the trimmed value is empty, giving a visible non-empty guard instead of the current silent no-op on empty submit.

## 4. P6/P7 — Icons and drag-handle visibility

Add `lucide-react` as a new frontend dependency (no icon library currently exists in `package.json`).

**Icon swaps in `ListView.tsx`:**
- `⠿` (both `MilestoneSection`'s and `SortableTaskRow`'s drag handles) → `<GripVertical size={16} />`.
- `▶`/`▼` (both `MilestoneSection`'s and `NoMilestoneSection`'s collapse toggles) → a single `<ChevronRight size={16} className={collapsed ? '' : 'rotate-90'} />` with `transition-transform` on the icon, replacing the two-glyph conditional with one icon that rotates.

**Handle visibility (P6):** today, milestone handles are always visible at muted opacity (`text-border-strong hover:text-muted`) while task handles are hidden until hover (`opacity-0 group-hover:opacity-100`) — the design review explicitly calls this out as an inconsistency. `SortableTaskRow`'s handle drops `opacity-0 group-hover:opacity-100` and adopts the same always-visible-muted treatment already used by milestone handles (`text-border-strong hover:text-muted`), so both are consistent and drag affordance is discoverable without a stray hover.

Scope is limited to `ListView.tsx` — `KanbanCard.tsx` has no separate drag handle (the whole card is draggable via `useDraggable` on the card root), so P6/P7 don't touch the Kanban board.

## 5. P8 — Pencil affordance on inline-edit

`InlineEdit.tsx`'s non-editing (`span`) branch gains a trailing `<Pencil size={12} />` next to the value text:

```tsx
<span onClick={startEdit} className={`${className} inline-flex items-center gap-1 hover:underline`} style={{ cursor: 'text' }}>
  {value}
  <Pencil size={12} className="text-border-strong" />
</span>
```

The icon is **always rendered at muted opacity**, not hover-gated — the same "always visible, muted" precedent just established for P6 drag handles. This is a deliberate correction from the initial hover-only sketch: the app has no `@media (hover: hover)` handling anywhere and only one responsive breakpoint total (`Dashboard.tsx`'s grid), so a purely `hover:opacity-100` icon would never render on touch devices, silently defeating the point of P8 (teaching the inline-edit gesture) for anyone on mobile. Making it always-visible means desktop and touch see the identical cue, and it still brightens on container hover for mouse users via the existing `hover:underline` sibling behavior (no extra hover wiring needed on the icon itself).

No change to `InlineEdit`'s edit/commit/cancel logic or its props — this is a rendering-only addition in the non-editing branch. `InlineEdit` currently has exactly one consumer (`MilestoneSection`'s name), so no prop needed to opt in/out.

## 6. Testing

- **P1:** `TaskDetailModal.test.tsx` — mock `updateTask` to resolve, assert the edited field gains the flash class after blur/change and loses it after the timeout (fake timers). A second test mocks `updateTask` to reject and asserts no flash class is ever applied.
- **P4:** `ListView.test.tsx` — assert the `+ Add` button is `disabled` with an empty/whitespace input, enabled once text is entered, and that clicking it calls `addTask` with the same payload Enter already produces.
- **P6/P7:** `ListView.test.tsx` — assert the grip icon renders in both milestone and task rows (via `lucide-react`'s rendered `svg` element or a `data-testid`), and that the task row's handle wrapper no longer carries an `opacity-0` class.
- **P8:** `InlineEdit.test.tsx` — assert the pencil icon is present in the DOM in the default (non-hover, non-editing) render, and that clicking the span still enters edit mode as it does today.

No backend tests — nothing in this feature set touches `src/` (Rust) or `migrations/`.

## 7. Ops

No new services, no schema changes, no deployment-tooling changes. `lucide-react` is a small (~tree-shaken to only the icons imported), dependency-free icon library — no bundle-size concern worth flagging.
