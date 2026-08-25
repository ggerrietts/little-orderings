# Interaction Polish & Feedback Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Implement the remaining outstanding "P — Interaction Polish & Feedback" items from `docs/design-review.md`: auto-save confirmation (P1), an explicit add-task button (P4), consistent always-visible SVG drag handles and an animated chevron (P6/P7), and a touch-safe pencil affordance teaching the milestone inline-edit gesture (P8).

**Architecture:** Five sequential, independently-testable changes to the existing React frontend — one dependency addition followed by four component-level changes to `ListView.tsx`, `InlineEdit.tsx`, and `TaskDetailModal.tsx`. No backend, schema, or `ProjectContext` signature changes.

**Tech Stack:** React 19 + Vite (CSR), Tailwind v4 (`@theme` CSS custom properties), Vitest + Testing Library + `@testing-library/user-event`, `lucide-react` (new).

## Global Constraints

- Frontend-only. Nothing in `src/` (Rust) or `migrations/` changes.
- Only new dependency: `lucide-react`. No other icon library, no toast/notification library.
- Use existing CSS token classes only (`border-success`, `ring-success`, `border-border`, `text-border-strong`, `text-muted`, etc., defined in `frontend/src/index.css`) — no hardcoded hex colors or ad-hoc classes.
- This app has no `@media (hover: hover)` handling and only one responsive breakpoint total (`Dashboard.tsx`'s grid) — any new affordance must render identically on touch and desktop, i.e. **always visible at muted opacity**, never gated behind `opacity-0 group-hover:opacity-100` or hover-only rendering.
- P2 (× close button), P3 (in-modal delete confirmation), P5 (`hover:underline` on milestone names) are already implemented — do not re-touch them. P9 (N-key shortcut) is out of scope for this plan.
- Every task must leave `npm test -- --run` (in `frontend/`) fully green before its commit.

---

### Task 1: Add lucide-react icon dependency

**Files:**
- Modify: `frontend/package.json`
- Modify: `frontend/package-lock.json`

**Interfaces:**
- Produces: the `lucide-react` package, importable as `import { IconName } from 'lucide-react'`. Confirmed (by rendering `Pencil`, `GripVertical`, `ChevronRight` to static markup) that each icon renders `<svg class="lucide lucide-<kebab-name>" aria-hidden="true" ...>` — e.g. `lucide-pencil`, `lucide-grip-vertical`, `lucide-chevron-right`. Later tasks' tests query on these exact class names.

- [ ] **Step 1: Install the dependency**

Run from `frontend/`:
```bash
npm install lucide-react
```
Verify `frontend/package.json` now lists `"lucide-react"` under `"dependencies"`.

- [ ] **Step 2: Confirm the baseline suite is unaffected**

Run: `npm test -- --run`
Expected: `Test Files 13 passed (13)`, `Tests 77 passed (77)` — same counts as before installing (a dependency add with no code changes yet shouldn't move these numbers).

- [ ] **Step 3: Commit**

```bash
git add frontend/package.json frontend/package-lock.json
git commit -m "chore: add lucide-react for interaction-polish icons"
```

---

### Task 2: P4 — Explicit add-task submit button

**Files:**
- Modify: `frontend/src/components/ListView.tsx:339-362` (the `AddTaskRow` function)
- Test: `frontend/src/components/ListView.test.tsx`

**Interfaces:**
- Consumes: `useProject().addTask` (existing, unchanged: `(input: CreateTaskInput) => Promise<void>`).
- Produces: no new exports. `AddTaskRow`'s rendered form now contains a `<button type="submit">+ Add</button>` alongside its existing text input.

- [ ] **Step 1: Write the failing test**

Append to `frontend/src/components/ListView.test.tsx`:

```tsx
test('the add-task button is disabled until text is entered, then submits on click', async () => {
  const user = userEvent.setup()
  const addTask = vi.fn().mockResolvedValue(undefined)
  renderList(makeCtx([m1], [], { addTask }))
  const buttons = screen.getAllByRole('button', { name: '+ Add' })
  expect(buttons[0]).toBeDisabled()

  const inputs = screen.getAllByPlaceholderText(/add a task/i)
  await user.type(inputs[0], 'New task')
  expect(buttons[0]).toBeEnabled()

  await user.click(buttons[0])
  expect(addTask).toHaveBeenCalledWith({ title: 'New task', milestone_id: 10 })
})
```

- [ ] **Step 2: Run test to verify it fails**

Run: `npm test -- --run ListView`
Expected: FAIL — no button with accessible name `"+ Add"` exists yet (only `"+ Add milestone"`, which doesn't match the exact-string query).

- [ ] **Step 3: Implement the button**

Replace `AddTaskRow` in `frontend/src/components/ListView.tsx` (lines 339-362) with:

```tsx
function AddTaskRow({ milestoneId }: { milestoneId: number | null }) {
  const [value, setValue] = useState('')
  const { addTask } = useProject()

  async function handleSubmit(e: React.FormEvent) {
    e.preventDefault()
    const trimmed = value.trim()
    if (!trimmed) return
    await addTask(milestoneId != null ? { title: trimmed, milestone_id: milestoneId } : { title: trimmed })
    setValue('')
  }

  return (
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
  )
}
```

- [ ] **Step 4: Run test to verify it passes**

Run: `npm test -- --run ListView`
Expected: PASS — all `ListView.test.tsx` tests green, including the existing Enter-key submission tests (the form's `onSubmit` is unchanged).

- [ ] **Step 5: Commit**

```bash
git add frontend/src/components/ListView.tsx frontend/src/components/ListView.test.tsx
git commit -m "feat: add explicit submit button to the add-task row"
```

---

### Task 3: P8 — Pencil affordance on milestone inline-edit

**Files:**
- Modify: `frontend/src/components/InlineEdit.tsx`
- Test: `frontend/src/components/InlineEdit.test.tsx`

**Interfaces:**
- Consumes: `Pencil` from `lucide-react` (Task 1).
- Produces: no prop or behavior changes to `InlineEdit` — this is a rendering-only addition to the non-editing (`span`) branch.

- [ ] **Step 1: Write the failing test**

Append to `frontend/src/components/InlineEdit.test.tsx`:

```tsx
test('shows a pencil affordance next to the value, even without hovering', () => {
  const { container } = render(<InlineEdit value="hello" onSave={vi.fn()} />)
  expect(container.querySelector('svg.lucide-pencil')).toBeInTheDocument()
})
```

- [ ] **Step 2: Run test to verify it fails**

Run: `npm test -- --run InlineEdit`
Expected: FAIL — no `svg.lucide-pencil` in the DOM yet.

- [ ] **Step 3: Implement the pencil affordance**

In `frontend/src/components/InlineEdit.tsx`, add the import and replace the non-editing return:

```tsx
import { useEffect, useRef, useState } from 'react'
import { Pencil } from 'lucide-react'
```

```tsx
  return (
    <span onClick={startEdit} className={`${className} inline-flex items-center gap-1 hover:underline`} style={{ cursor: 'text' }}>
      {value}
      <Pencil size={12} className="text-border-strong" />
    </span>
  )
```

The icon is rendered unconditionally (not `group-hover`-gated) per the Global Constraints touch/hover rule — it's visible identically on desktop and touch, and still visually reads as "brightening" alongside the sibling `hover:underline` text on mouse hover since the underline itself is the primary hover cue.

- [ ] **Step 4: Run test to verify it passes**

Run: `npm test -- --run InlineEdit`
Expected: PASS — all 7 tests green. The existing `getByText('hello')` queries still resolve because the `<svg>` carries no text content, so `hello` remains the span's only text.

- [ ] **Step 5: Commit**

```bash
git add frontend/src/components/InlineEdit.tsx frontend/src/components/InlineEdit.test.tsx
git commit -m "feat: add pencil affordance to inline-edit"
```

---

### Task 4: P6/P7 — SVG grip/chevron icons and consistent handle visibility

**Files:**
- Modify: `frontend/src/components/ListView.tsx` (imports; `MilestoneSection` lines 110-168; `NoMilestoneSection` lines 170-193; `SortableTaskRow` lines 259-337)
- Test: `frontend/src/components/ListView.test.tsx`

**Interfaces:**
- Consumes: `GripVertical`, `ChevronRight` from `lucide-react` (Task 1).
- Produces: no signature changes. Grip handles now render `<svg class="lucide lucide-grip-vertical">`; collapse chevrons render `<svg class="lucide lucide-chevron-right">` that carries a `rotate-90` class when expanded.

- [ ] **Step 1: Write the failing tests**

Append to `frontend/src/components/ListView.test.tsx`:

```tsx
test('drag handles are always visible (not hover-gated) and use the SVG grip icon', () => {
  const { container } = renderList(makeCtx([m1], [t1]))
  const handles = container.querySelectorAll('span.cursor-grab')
  expect(handles.length).toBe(2) // one milestone handle, one task handle
  handles.forEach(handle => {
    expect(handle.className).not.toContain('opacity-0')
    expect(handle.querySelector('svg.lucide-grip-vertical')).toBeInTheDocument()
  })
})

test('milestone collapse chevron rotates between expanded and collapsed', async () => {
  const user = userEvent.setup()
  const { container } = renderList(makeCtx([m1], [t1]))
  const collapseButton = screen.getAllByRole('button').find(b => b.querySelector('svg.lucide-chevron-right'))!

  expect(collapseButton.querySelector('svg')!.getAttribute('class')).toContain('rotate-90') // expanded by default

  await user.click(collapseButton)
  expect(collapseButton.querySelector('svg')!.getAttribute('class')).not.toContain('rotate-90')
})
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `npm test -- --run ListView`
Expected: FAIL — no `svg.lucide-grip-vertical`/`svg.lucide-chevron-right` exist yet, and the task handle still carries `opacity-0`.

- [ ] **Step 3: Add the import**

In `frontend/src/components/ListView.tsx`, add after the existing `date-fns` import:

```tsx
import { ChevronRight, GripVertical } from 'lucide-react'
```

- [ ] **Step 4: Update `MilestoneSection`'s handle and chevron**

Replace (within `MilestoneSection`, lines ~132-144):

```tsx
        <span
          {...attributes}
          {...listeners}
          className="cursor-grab text-border-strong hover:text-muted select-none"
        >
          ⠿
        </span>
        <button
          onClick={() => setCollapsed(c => !c)}
          className="text-muted hover:text-text"
        >
          {collapsed ? '▶' : '▼'}
        </button>
```

with:

```tsx
        <span
          {...attributes}
          {...listeners}
          className="cursor-grab text-border-strong hover:text-muted select-none"
        >
          <GripVertical size={16} />
        </span>
        <button
          onClick={() => setCollapsed(c => !c)}
          className="text-muted hover:text-text"
        >
          <ChevronRight size={16} className={`transition-transform ${collapsed ? '' : 'rotate-90'}`} />
        </button>
```

- [ ] **Step 5: Update `NoMilestoneSection`'s chevron**

Replace (within `NoMilestoneSection`, lines ~175-179):

```tsx
        <button
          onClick={() => setCollapsed(c => !c)}
          className="text-muted hover:text-text"
        >
          {collapsed ? '▶' : '▼'}
        </button>
```

with:

```tsx
        <button
          onClick={() => setCollapsed(c => !c)}
          className="text-muted hover:text-text"
        >
          <ChevronRight size={16} className={`transition-transform ${collapsed ? '' : 'rotate-90'}`} />
        </button>
```

- [ ] **Step 6: Update `SortableTaskRow`'s handle**

Replace (within `SortableTaskRow`, lines ~286-292):

```tsx
      <span
        {...attributes}
        {...listeners}
        className="cursor-grab text-border hover:text-muted opacity-0 group-hover:opacity-100"
      >
        ⠿
      </span>
```

with:

```tsx
      <span
        {...attributes}
        {...listeners}
        className="cursor-grab text-border-strong hover:text-muted"
      >
        <GripVertical size={16} />
      </span>
```

This drops the `opacity-0 group-hover:opacity-100` hover-gate and switches `text-border` → `text-border-strong`, matching the milestone handle's always-visible-muted treatment exactly.

- [ ] **Step 7: Run tests to verify they pass**

Run: `npm test -- --run ListView`
Expected: PASS — all `ListView.test.tsx` tests green.

- [ ] **Step 8: Commit**

```bash
git add frontend/src/components/ListView.tsx frontend/src/components/ListView.test.tsx
git commit -m "feat: replace glyph drag handles/chevrons with SVG icons, always-visible handles"
```

---

### Task 5: P1 — Auto-save confirmation (per-field border flash)

**Files:**
- Modify: `frontend/src/components/TaskDetailModal.tsx`
- Test: `frontend/src/components/TaskDetailModal.test.tsx`

**Interfaces:**
- Consumes: `useProject()`'s existing `updateTask`, `assignUser`, `unassignUser` (unchanged signatures).
- Produces: no new exports. Internal `flash`/`commit`/`borderClass` helpers are private to the component.

- [ ] **Step 1: Write the failing tests for the title field**

Append to `frontend/src/components/TaskDetailModal.test.tsx`:

```tsx
test('a successful title save flashes the field, then clears after ~900ms', async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true })
  const user = userEvent.setup()
  const updateTask = vi.fn().mockResolvedValue(undefined)
  render(
    <ProjectContext.Provider value={makeCtx({ updateTask })}>
      <TaskDetailModal />
    </ProjectContext.Provider>
  )
  const title = screen.getByLabelText('Title')
  await user.clear(title)
  await user.type(title, 'New title')
  await user.tab()

  await waitFor(() => expect(title.className).toContain('border-success'))

  await vi.advanceTimersByTimeAsync(1000)
  expect(title.className).not.toContain('border-success')

  vi.useRealTimers()
})

test('a rejected save does not flash the field', async () => {
  const user = userEvent.setup()
  const updateTask = vi.fn().mockRejectedValue(new Error('conflict'))
  render(
    <ProjectContext.Provider value={makeCtx({ updateTask })}>
      <TaskDetailModal />
    </ProjectContext.Provider>
  )
  const title = screen.getByLabelText('Title')
  await user.clear(title)
  await user.type(title, 'New title')
  await user.tab()

  await waitFor(() => expect(updateTask).toHaveBeenCalled())
  expect(title.className).not.toContain('border-success')
})
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `npm test -- --run TaskDetailModal`
Expected: FAIL — `border-success` never appears on the title field (no flash mechanism exists yet).

- [ ] **Step 3: Implement the flash mechanism and wire the title field**

In `frontend/src/components/TaskDetailModal.tsx`, change the import line to add `useRef`:

```tsx
import { useEffect, useRef, useState } from 'react'
```

Replace the component's opening state/effects block (from `const [confirmingDelete, setConfirmingDelete] = useState(false)` through `if (!task) return null`) with:

```tsx
  const [confirmingDelete, setConfirmingDelete] = useState(false)
  const [flashing, setFlashing] = useState<Set<string>>(new Set())
  const timeoutsRef = useRef<Map<string, ReturnType<typeof setTimeout>>>(new Map())

  const task = selectedTaskId != null
    ? tasks.find(t => t.id === selectedTaskId) ?? null
    : null

  useEffect(() => {
    setConfirmingDelete(false)
  }, [selectedTaskId])

  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if (e.key === 'Escape') setSelectedTaskId(null)
    }
    document.addEventListener('keydown', onKey)
    return () => document.removeEventListener('keydown', onKey)
  }, [setSelectedTaskId])

  useEffect(() => {
    const timeouts = timeoutsRef.current
    return () => { timeouts.forEach(t => clearTimeout(t)) }
  }, [])

  if (!task) return null
```

Then replace `async function handleDelete() { ... }` with `handleDelete` followed by the new helpers:

```tsx
  async function handleDelete() {
    await deleteTask(task!.id)
    setSelectedTaskId(null)
  }

  function flash(field: string) {
    const existing = timeoutsRef.current.get(field)
    if (existing) clearTimeout(existing)
    setFlashing(prev => new Set(prev).add(field))
    timeoutsRef.current.set(field, setTimeout(() => {
      setFlashing(prev => {
        const next = new Set(prev)
        next.delete(field)
        return next
      })
      timeoutsRef.current.delete(field)
    }, 900))
  }

  async function commit(field: string, updater: () => Promise<void>) {
    try {
      await updater()
    } catch {
      return
    }
    flash(field)
  }

  function borderClass(field: string, base = 'border-border') {
    return flashing.has(field) ? 'border-success ring-1 ring-success' : base
  }
```

Then wire the title input (replace its `onBlur` and `className`):

```tsx
          <input
            key={`title-${task.id}-${task.version}`}
            type="text"
            aria-label="Title"
            defaultValue={task.title}
            onBlur={e => {
              const value = e.target.value.trim()
              if (value && value !== task.title) {
                commit('title', () => updateTask(task.id, { title: value }))
              }
            }}
            className={`w-full bg-transparent text-text text-lg font-semibold border-b ${borderClass('title')} focus:outline-none focus:border-accent pb-1 transition-colors duration-700`}
          />
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `npm test -- --run TaskDetailModal`
Expected: PASS — the two new tests plus all pre-existing `TaskDetailModal.test.tsx` tests green.

- [ ] **Step 5: Write a failing test confirming the remaining fields are wired**

Append:

```tsx
test('changing the status select also flashes its field', async () => {
  const user = userEvent.setup()
  const updateTask = vi.fn().mockResolvedValue(undefined)
  render(
    <ProjectContext.Provider value={makeCtx({ updateTask })}>
      <TaskDetailModal />
    </ProjectContext.Provider>
  )
  const status = screen.getByLabelText(/status/i)
  await user.selectOptions(status, 'blocked')
  await waitFor(() => expect(status.className).toContain('border-success'))
})
```

- [ ] **Step 6: Run test to verify it fails**

Run: `npm test -- --run TaskDetailModal`
Expected: FAIL — the status field isn't wired to `commit`/`borderClass` yet.

- [ ] **Step 7: Wire the remaining fields**

Description textarea — replace its `onBlur` and `className`:

```tsx
          <textarea
            key={`description-${task.id}-${task.version}`}
            aria-label="Description"
            defaultValue={task.description ?? ''}
            onBlur={e => commit('description', () => updateTask(task.id, {
              description: e.target.value || null,
            }))}
            rows={3}
            placeholder="Add a description…"
            className={`w-full bg-canvas text-text text-sm rounded-lg px-3 py-2 border ${borderClass('description')} focus:outline-none focus:border-accent resize-none placeholder:text-muted transition-colors duration-700`}
          />
```

Status select — replace its `onChange` and `className`:

```tsx
              <select
                aria-label="Status"
                value={task.status}
                onChange={e => commit('status', () => updateTask(task.id, {
                  status: e.target.value as Parameters<typeof updateTask>[1]['status'],
                }))}
                className={`w-full bg-canvas text-text text-sm rounded-lg px-3 py-2 border ${borderClass('status')} focus:outline-none focus:border-accent transition-colors duration-700`}
              >
```

Priority select — replace its `onChange` and `className`:

```tsx
              <select
                aria-label="Priority"
                value={task.priority}
                onChange={e => commit('priority', () => updateTask(task.id, {
                  priority: e.target.value as Parameters<typeof updateTask>[1]['priority'],
                }))}
                className={`w-full bg-canvas text-text text-sm rounded-lg px-3 py-2 border ${borderClass('priority')} focus:outline-none focus:border-accent transition-colors duration-700`}
              >
```

Due date input — replace its `onChange` and `className`:

```tsx
            <input
              key={`due-date-${task.id}-${task.version}`}
              type="date"
              aria-label="Due date"
              defaultValue={task.due_date ?? ''}
              onChange={e => commit('due_date', () => updateTask(task.id, {
                due_date: e.target.value || null,
              }))}
              className={`w-full bg-canvas text-text text-sm rounded-lg px-3 py-2 border ${borderClass('due_date')} focus:outline-none focus:border-accent transition-colors duration-700`}
            />
```

Milestone select — replace its `onChange` and `className`:

```tsx
            <select
              aria-label="Milestone"
              value={task.milestone_id ?? ''}
              onChange={e => {
                const raw = e.target.value
                commit('milestone', () => updateTask(task.id, { milestone_id: raw === '' ? null : Number(raw) }))
              }}
              className={`w-full bg-canvas text-text text-sm rounded-lg px-3 py-2 border ${borderClass('milestone')} focus:outline-none focus:border-accent transition-colors duration-700`}
            >
```

Assignees section — wrap the outer container and route both mutations through `commit`:

```tsx
          <div className={`border rounded-lg p-2 -m-2 transition-colors duration-700 ${borderClass('assignees', 'border-transparent')}`}>
            <span className="text-xs text-muted block mb-2">Assignees</span>
            <div className="flex flex-wrap gap-2 mb-2">
              {task.assignees.map(a => (
                <span
                  key={a.user_id}
                  className="flex items-center gap-1 bg-accent-subtle text-sm text-accent-muted px-2 py-1 rounded-full"
                >
                  {a.username}
                  <button
                    onClick={() => commit('assignees', () => unassignUser(task.id, a.user_id))}
                    className="text-muted hover:text-text ml-1"
                    aria-label={`Remove ${a.username}`}
                  >
                    ×
                  </button>
                </span>
              ))}
            </div>
            {unassigned.length > 0 && (
              <select
                aria-label="Assign user"
                value=""
                onChange={e => {
                  if (e.target.value) commit('assignees', () => assignUser(task.id, Number(e.target.value)))
                }}
                className="bg-canvas text-text text-sm rounded-lg px-3 py-2 border border-border focus:outline-none focus:border-accent"
              >
                <option value="">Assign…</option>
                {unassigned.map(m => (
                  <option key={m.user_id} value={m.user_id}>{m.username}</option>
                ))}
              </select>
            )}
          </div>
```

- [ ] **Step 8: Run tests to verify they pass**

Run: `npm test -- --run TaskDetailModal`
Expected: PASS — all `TaskDetailModal.test.tsx` tests green (10 total: the original 7, plus the 3 added in this task).

- [ ] **Step 9: Run the full frontend suite**

Run (from `frontend/`): `npm test -- --run`
Expected: all 13 test files pass (no new test files were created — only existing ones modified), 84 tests total (the original 77, plus 1 from Task 2, 1 from Task 3, 2 from Task 4, and 3 from this task).

- [ ] **Step 10: Commit**

```bash
git add frontend/src/components/TaskDetailModal.tsx frontend/src/components/TaskDetailModal.test.tsx
git commit -m "feat: flash a field's border on successful auto-save in the task modal"
```
