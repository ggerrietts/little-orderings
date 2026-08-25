import { render, screen, waitFor, act } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, vi } from 'vitest'
import { TaskDetailModal } from './TaskDetailModal'
import { ProjectContext } from '../contexts/ProjectContext'
import type { MilestoneSummary, TaskWithAssignees } from '../types'

// Unconditional, so a mid-test failure in a fake-timer test cannot leak fake
// timers into everything that runs after it.
afterEach(() => vi.useRealTimers())

const milestone: MilestoneSummary = {
  id: 10, name: 'M1', description: null, status: 'open',
  target_date: null, due_date: null, sort_order: 0, version: 1, task_count: 1,
}
const task: TaskWithAssignees = {
  id: 100, project_id: 1, milestone_id: 10, title: 'Build login', description: 'Some details',
  status: 'todo', priority: 'normal', due_date: null,
  sort_order: 0, version: 1, created_by: 1, created_at: null, updated_at: null, assignees: [],
}

function makeCtx(overrides: Record<string, unknown> = {}) {
  return {
    project: null, members: [], loading: false,
    milestones: [milestone], tasks: [task],
    selectedTaskId: 100, setSelectedTaskId: vi.fn(),
    addMilestone: vi.fn(), updateMilestone: vi.fn(),
    deleteMilestone: vi.fn(), reorderMilestone: vi.fn(),
    addTask: vi.fn(), updateTask: vi.fn(),
    deleteTask: vi.fn(), reorderTask: vi.fn(),
    assignUser: vi.fn(), unassignUser: vi.fn(),
    addMember: vi.fn(), removeMember: vi.fn(), updateMemberRole: vi.fn(),
    ...overrides,
  }
}

test('renders task title and description', () => {
  render(
    <ProjectContext.Provider value={makeCtx()}>
      <TaskDetailModal />
    </ProjectContext.Provider>
  )
  expect(screen.getByDisplayValue('Build login')).toBeInTheDocument()
  expect(screen.getByDisplayValue('Some details')).toBeInTheDocument()
})

test('changing status select calls updateTask', async () => {
  const user = userEvent.setup()
  const updateTask = vi.fn().mockResolvedValue(undefined)
  render(
    <ProjectContext.Provider value={makeCtx({ updateTask })}>
      <TaskDetailModal />
    </ProjectContext.Provider>
  )
  await user.selectOptions(screen.getByLabelText(/status/i), 'blocked')
  expect(updateTask).toHaveBeenCalledWith(100, { status: 'blocked' })
})

test('changing milestone select to "No milestone" clears it', async () => {
  const user = userEvent.setup()
  const updateTask = vi.fn().mockResolvedValue(undefined)
  render(
    <ProjectContext.Provider value={makeCtx({ updateTask })}>
      <TaskDetailModal />
    </ProjectContext.Provider>
  )
  await user.selectOptions(screen.getByLabelText(/milestone/i), '')
  expect(updateTask).toHaveBeenCalledWith(100, { milestone_id: null })
})

test('pressing Escape closes the modal', async () => {
  const user = userEvent.setup()
  const setSelectedTaskId = vi.fn()
  render(
    <ProjectContext.Provider value={makeCtx({ setSelectedTaskId })}>
      <TaskDetailModal />
    </ProjectContext.Provider>
  )
  await user.keyboard('{Escape}')
  expect(setSelectedTaskId).toHaveBeenCalledWith(null)
})

test('delete button calls deleteTask and closes modal', async () => {
  const user = userEvent.setup()
  const deleteTask = vi.fn().mockResolvedValue(undefined)
  const setSelectedTaskId = vi.fn()
  render(
    <ProjectContext.Provider value={makeCtx({ deleteTask, setSelectedTaskId })}>
      <TaskDetailModal />
    </ProjectContext.Provider>
  )
  await user.click(screen.getByRole('button', { name: /delete task/i }))
  await user.click(screen.getByRole('button', { name: /^delete$/i }))
  await waitFor(() => expect(deleteTask).toHaveBeenCalledWith(100))
  expect(setSelectedTaskId).toHaveBeenCalledWith(null)
})

test('a version bump remounts the title field with the corrected value', async () => {
  const user = userEvent.setup()
  const { rerender } = render(
    <ProjectContext.Provider value={makeCtx()}>
      <TaskDetailModal />
    </ProjectContext.Provider>
  )

  const title = screen.getByLabelText('Title') as HTMLInputElement
  await user.clear(title)
  await user.type(title, 'My unsaved draft')
  expect(title).toHaveValue('My unsaved draft')

  const changedTask: TaskWithAssignees = { ...task, title: 'Changed elsewhere', version: 2 }
  rerender(
    <ProjectContext.Provider value={makeCtx({ tasks: [changedTask] })}>
      <TaskDetailModal />
    </ProjectContext.Provider>
  )

  expect(screen.getByLabelText('Title')).toHaveValue('Changed elsewhere')
})

test('a background refresh with no version change does not touch an in-progress draft', async () => {
  const user = userEvent.setup()
  const { rerender } = render(
    <ProjectContext.Provider value={makeCtx()}>
      <TaskDetailModal />
    </ProjectContext.Provider>
  )

  const title = screen.getByLabelText('Title') as HTMLInputElement
  await user.clear(title)
  await user.type(title, 'My unsaved draft')

  // Same task id, same version — simulates an unrelated background refresh
  // (e.g. someone else edited the description, not the title).
  const refreshedTask: TaskWithAssignees = { ...task, description: 'Updated elsewhere' }
  rerender(
    <ProjectContext.Provider value={makeCtx({ tasks: [refreshedTask] })}>
      <TaskDetailModal />
    </ProjectContext.Provider>
  )

  expect(screen.getByLabelText('Title')).toHaveValue('My unsaved draft')
})

test('a successful title save flashes the field, then clears after ~900ms', async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true })
  const user = userEvent.setup()
  const updateTask = vi.fn().mockResolvedValue(true)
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

  await act(async () => { await vi.advanceTimersByTimeAsync(1000) })
  expect(title.className).not.toContain('border-success')
})

test('a rejected save does not flash the field', async () => {
  const user = userEvent.setup()
  // commit() logs unexpected save failures; silence the expected noise.
  const errorSpy = vi.spyOn(console, 'error').mockImplementation(() => {})
  const updateTask = vi.fn().mockRejectedValue(new Error('boom'))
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
  await waitFor(() => expect(errorSpy).toHaveBeenCalled())
  errorSpy.mockRestore()
})

test('a 409 conflict (resolved false, not rejected) does not flash the field', async () => {
  const user = userEvent.setup()
  const updateTask = vi.fn().mockResolvedValue(false)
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
