import { useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { useProject } from '../contexts/ProjectContext'

export function TaskDetailModal() {
  const {
    selectedTaskId, setSelectedTaskId,
    milestones, tasks, members,
    updateTask, deleteTask, assignUser, unassignUser,
  } = useProject()

  const [confirmingDelete, setConfirmingDelete] = useState(false)
  const [flashing, setFlashing] = useState<Set<string>>(new Set())
  const timeoutsRef = useRef<Map<string, ReturnType<typeof setTimeout>>>(new Map())

  const task = selectedTaskId != null
    ? tasks.find(t => t.id === selectedTaskId) ?? null
    : null

  useEffect(() => {
    setConfirmingDelete(false)
    // Otherwise switching tasks within the ~900ms flash window shows a stale
    // success flash on the newly-opened task's field.
    setFlashing(new Set())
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

  // Only a genuine save flashes. `updateTask` resolves `false` on a version
  // conflict (the typed value was discarded), which must read as a failure —
  // `assignUser`/`unassignUser` resolve `undefined`, which still counts as
  // success.
  async function commit(field: string, updater: () => Promise<boolean | void>) {
    let ok: boolean | void
    try {
      ok = await updater()
    } catch (err) {
      console.error(`Failed to save ${field}:`, err)
      return
    }
    if (ok === false) return
    flash(field)
  }

  function borderClass(field: string, base = 'border-border') {
    // `focus:border-success` is required: the onChange-driven fields are still
    // focused when the flash fires, and `focus:border-accent` (specificity
    // 0,2,0) would otherwise outrank a bare `border-success` (0,1,0).
    return flashing.has(field) ? 'border-success focus:border-success ring-1 ring-success' : base
  }

  const assignedIds = new Set(task.assignees.map(a => a.user_id))
  const unassigned = members.filter(m => !assignedIds.has(m.user_id))

  return createPortal(
    <div
      className="fixed inset-0 bg-text/40 flex items-center justify-center z-50 p-4"
      onClick={() => setSelectedTaskId(null)}
    >
      <div
        className="bg-surface rounded-xl w-full max-w-lg max-h-[90vh] overflow-y-auto relative border border-border shadow-xl"
        onClick={e => e.stopPropagation()}
      >
        <button
          onClick={() => setSelectedTaskId(null)}
          aria-label="Close"
          className="absolute top-4 right-4 text-muted hover:text-text transition-colors text-lg leading-none"
        >
          ×
        </button>
        <div className="p-6 space-y-4">
          {/* Title */}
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

          {/* Description */}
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

          {/* Status + Priority */}
          <div className="grid grid-cols-2 gap-3">
            <label className="block">
              <span className="text-xs text-muted block mb-1">Status</span>
              <select
                aria-label="Status"
                value={task.status}
                onChange={e => commit('status', () => updateTask(task.id, {
                  status: e.target.value as Parameters<typeof updateTask>[1]['status'],
                }))}
                className={`w-full bg-canvas text-text text-sm rounded-lg px-3 py-2 border ${borderClass('status')} focus:outline-none focus:border-accent transition-colors duration-700`}
              >
                <option value="todo">Todo</option>
                <option value="in_progress">In Progress</option>
                <option value="blocked">Blocked</option>
                <option value="done">Done</option>
                <option value="cancelled">Cancelled</option>
              </select>
            </label>

            <label className="block">
              <span className="text-xs text-muted block mb-1">Priority</span>
              <select
                aria-label="Priority"
                value={task.priority}
                onChange={e => commit('priority', () => updateTask(task.id, {
                  priority: e.target.value as Parameters<typeof updateTask>[1]['priority'],
                }))}
                className={`w-full bg-canvas text-text text-sm rounded-lg px-3 py-2 border ${borderClass('priority')} focus:outline-none focus:border-accent transition-colors duration-700`}
              >
                <option value="low">Low</option>
                <option value="normal">Normal</option>
                <option value="high">High</option>
                <option value="urgent">Urgent</option>
              </select>
            </label>
          </div>

          {/* Due date */}
          <label className="block">
            <span className="text-xs text-muted block mb-1">Due date</span>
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
          </label>

          {/* Milestone */}
          <label className="block">
            <span className="text-xs text-muted block mb-1">Milestone</span>
            <select
              aria-label="Milestone"
              value={task.milestone_id ?? ''}
              onChange={e => {
                const raw = e.target.value
                commit('milestone', () => updateTask(task.id, { milestone_id: raw === '' ? null : Number(raw) }))
              }}
              className={`w-full bg-canvas text-text text-sm rounded-lg px-3 py-2 border ${borderClass('milestone')} focus:outline-none focus:border-accent transition-colors duration-700`}
            >
              <option value="">No milestone</option>
              {milestones.map(m => (
                <option key={m.id} value={m.id}>{m.name}</option>
              ))}
            </select>
          </label>

          {/* Assignees */}
          <div className={`border rounded-lg p-2 -mx-2 -mt-2 transition-colors duration-700 ${borderClass('assignees', 'border-transparent')}`}>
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

          {/* Delete */}
          <div className="border-t border-border pt-4">
            {confirmingDelete ? (
              <div className="flex items-center gap-3">
                <span className="text-sm text-muted">Delete this task? This cannot be undone.</span>
                <button
                  onClick={handleDelete}
                  className="text-danger hover:text-danger/80 text-sm font-medium"
                >
                  Delete
                </button>
                <button
                  onClick={() => setConfirmingDelete(false)}
                  className="text-muted hover:text-text text-sm"
                >
                  Cancel
                </button>
              </div>
            ) : (
              <button
                onClick={() => setConfirmingDelete(true)}
                className="text-danger hover:text-danger/80 text-sm"
                aria-label="Delete task"
              >
                Delete task
              </button>
            )}
          </div>
        </div>
      </div>
    </div>,
    document.body,
  )
}
