import { render, screen, waitFor, act } from '@testing-library/react'
import { vi } from 'vitest'
import { ProjectProvider, useProject } from './ProjectContext'
import * as client from '../api/client'
import type { ProjectDetail, MilestoneSummary, TaskWithAssignees, ProjectMember } from '../types'

vi.mock('../api/client', async (importOriginal) => {
  const mod = await importOriginal<typeof client>()
  return {
    ...mod,
    projects: { get: vi.fn(), listMembers: vi.fn(), update: vi.fn() },
    tasks: { list: vi.fn(), create: vi.fn(), update: vi.fn(), delete: vi.fn(),
             assign: vi.fn(), unassign: vi.fn(), reorder: vi.fn() },
    milestones: { create: vi.fn(), update: vi.fn(), delete: vi.fn(), reorder: vi.fn() },
  }
})

const mockProjects = client.projects as Record<string, ReturnType<typeof vi.fn>>
const mockTasks = client.tasks as Record<string, ReturnType<typeof vi.fn>>

const milestone: MilestoneSummary = {
  id: 10, name: 'M1', description: null, status: 'open',
  target_date: null, due_date: null, sort_order: 0, version: 1, task_count: 1,
}
const task: TaskWithAssignees = {
  id: 100, milestone_id: 10, title: 'Do thing', description: null,
  status: 'todo', priority: 'normal', due_date: null, sort_order: 0, version: 1,
  created_by: 1, created_at: null, updated_at: null, assignees: [],
}
const project: ProjectDetail = {
  id: 1, name: 'Proj', description: null, status: 'active', version: 1,
  target_date: null, created_at: null, updated_at: null, milestones: [milestone],
}
const members: ProjectMember[] = [
  { user_id: 1, username: 'alice', email: 'a@b.com', role: 'owner' },
]

function TestConsumer() {
  const ctx = useProject()
  if (ctx.loading) return <div>loading</div>
  return (
    <div>
      <div data-testid="project-name">{ctx.project?.name}</div>
      <div data-testid="milestone-count">{ctx.milestones.length}</div>
      <div data-testid="task-count">{ctx.tasks.filter(t => t.milestone_id === 10).length}</div>
    </div>
  )
}

beforeEach(() => vi.resetAllMocks())

test('loads project, milestones, tasks, and members', async () => {
  mockProjects.get.mockResolvedValue(project)
  mockProjects.listMembers.mockResolvedValue(members)
  mockTasks.list.mockResolvedValue([task])

  render(<ProjectProvider projectId={1}><TestConsumer /></ProjectProvider>)

  expect(screen.getByText('loading')).toBeInTheDocument()
  await waitFor(() => expect(screen.getByTestId('project-name')).toHaveTextContent('Proj'))
  expect(screen.getByTestId('milestone-count')).toHaveTextContent('1')
  expect(screen.getByTestId('task-count')).toHaveTextContent('1')
})

test('addTask appends to the correct milestone bucket', async () => {
  mockProjects.get.mockResolvedValue(project)
  mockProjects.listMembers.mockResolvedValue(members)
  mockTasks.list.mockResolvedValue([task])

  const newTask: TaskWithAssignees = { ...task, id: 101, title: 'New' }
  mockTasks.create.mockResolvedValue(newTask)

  let addTaskFn: ((input: client.CreateTaskInput) => Promise<void>) | undefined

  function Grabber() {
    const ctx = useProject()
    addTaskFn = ctx.addTask
    if (ctx.loading) return <div>loading</div>
    return <div data-testid="count">{ctx.tasks.filter(t => t.milestone_id === 10).length}</div>
  }

  render(<ProjectProvider projectId={1}><Grabber /></ProjectProvider>)
  await waitFor(() => screen.getByTestId('count'))

  // The post-mutation `refreshAll()` (fire-and-forget) will call
  // tasksApi.list() again after addTask's optimistic update — reflect the
  // newly created task so that refetch doesn't clobber the optimistic
  // state with the stale single-task list used for the initial load.
  mockTasks.list.mockResolvedValue([task, newTask])

  await act(async () => {
    await addTaskFn!({ title: 'New', milestone_id: 10 })
  })

  expect(screen.getByTestId('count')).toHaveTextContent('2')
})

test('updateProject calls projects.update and merges the result without losing milestones', async () => {
  // The post-mutation `refreshAll()` (fire-and-forget) will call
  // projectsApi.get() again after updateProject's optimistic update —
  // return the original (active) project for the initial load, then the
  // archived version for the refetch, so that call doesn't clobber the
  // optimistic state with stale data.
  mockProjects.get.mockResolvedValueOnce(project).mockResolvedValue({
    id: 1, name: 'Proj', description: null, status: 'archived', version: 2,
    target_date: null, created_at: null, updated_at: null, milestones: [milestone],
  })
  mockProjects.listMembers.mockResolvedValue(members)
  mockTasks.list.mockResolvedValue([task])
  mockProjects.update.mockResolvedValue({
    id: 1, name: 'Proj', description: null, status: 'archived', version: 2,
    target_date: null, created_at: null, updated_at: null,
  })

  function ArchiveConsumer() {
    const ctx = useProject()
    if (ctx.loading) return <div>loading</div>
    return (
      <div>
        <div data-testid="status">{ctx.project?.status}</div>
        <div data-testid="milestone-count">{ctx.milestones.length}</div>
        <button onClick={() => ctx.updateProject({ status: 'archived' })}>archive</button>
      </div>
    )
  }

  render(<ProjectProvider projectId={1}><ArchiveConsumer /></ProjectProvider>)
  await waitFor(() => expect(screen.getByTestId('status')).toHaveTextContent('active'))

  await act(async () => {
    screen.getByRole('button', { name: 'archive' }).click()
  })

  await waitFor(() => expect(screen.getByTestId('status')).toHaveTextContent('archived'))
  expect(mockProjects.update).toHaveBeenCalledWith(1, { status: 'archived', version: 1 })
  expect(screen.getByTestId('milestone-count')).toHaveTextContent('1')
})

test('a 409 on updateTask discards the draft, refetches, and surfaces a message', async () => {
  mockProjects.get.mockResolvedValue(project)
  mockProjects.listMembers.mockResolvedValue(members)
  mockTasks.list.mockResolvedValueOnce([task])

  const { ApiError } = await import('../api/client')
  mockTasks.update.mockRejectedValueOnce(new ApiError(409, 'This task was changed by someone else'))

  const refreshedTask: TaskWithAssignees = { ...task, title: 'Changed elsewhere', version: 2 }
  mockProjects.get.mockResolvedValueOnce(project)
  mockTasks.list.mockResolvedValueOnce([refreshedTask])

  let updateTaskFn: ((id: number, input: Omit<client.UpdateTaskInput, 'version'>) => Promise<boolean>) | undefined
  let conflictMessage: string | null = null

  function Grabber() {
    const ctx = useProject()
    updateTaskFn = ctx.updateTask
    conflictMessage = ctx.conflictMessage
    if (ctx.loading) return <div>loading</div>
    return <div data-testid="title">{ctx.tasks.find(t => t.id === 100)?.title}</div>
  }

  render(<ProjectProvider projectId={1}><Grabber /></ProjectProvider>)
  await waitFor(() => screen.getByTestId('title'))

  let result: boolean | undefined
  await act(async () => {
    result = await updateTaskFn!(100, { title: 'My stale edit' })
  })

  // A conflict is not a save: the caller must be able to tell it apart from
  // success (nothing may render a success affordance off this promise).
  expect(result).toBe(false)
  await waitFor(() => expect(screen.getByTestId('title')).toHaveTextContent('Changed elsewhere'))
  expect(conflictMessage).toBe('This task was changed by someone else')
})

test('background refresh polls every 45 seconds while the tab is visible', async () => {
  mockProjects.get.mockResolvedValue(project)
  mockProjects.listMembers.mockResolvedValue(members)
  mockTasks.list.mockResolvedValue([task])

  // Fake timers must be installed *before* the provider mounts. A
  // `setInterval` call made while real timers are active schedules a genuine
  // OS-level timer that `vi.advanceTimersByTime` can never affect, no matter
  // when fake timers are installed afterward (verified directly: an interval
  // created pre-install is not advanced by a post-install `tick()`). This
  // mirrors the already-working pattern in versionWatch.test.ts, which also
  // installs fake timers before `watch.start()` for the same interval shape.
  //
  // RTL's `waitFor` polls via a real `setInterval` and does not recognize
  // vitest's fake timers, so it hangs indefinitely once fake timers are
  // active (also verified directly). Use `vi.waitFor` instead, which is
  // fake-timer aware, exactly as versionWatch.test.ts does.
  vi.useFakeTimers()
  render(<ProjectProvider projectId={1}><TestConsumer /></ProjectProvider>)
  await vi.waitFor(() => expect(screen.getByTestId('project-name')).toHaveTextContent('Proj'))

  const callsBefore = mockTasks.list.mock.calls.length
  await act(async () => {
    await vi.advanceTimersByTimeAsync(45_000)
  })
  expect(mockTasks.list.mock.calls.length).toBe(callsBefore + 1)

  vi.useRealTimers()
})
