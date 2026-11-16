import { useCallback, useEffect, useRef, useState } from 'react'
import { operationPolicy, validatePlan } from '../../shared/plan.mjs'
import { demoDiff, demoRecovery, demoReflog, demoSnapshot, simulatePlan } from '@/lib/demo'
import { diagnoseGitError } from '../../shared/diagnostics.mjs'
import { checkoutFor } from '@/lib/plans'
import type {
  CloneRequest, CredentialRequest, Diagnosis, DiffRequest, DiffResult, GitExecutionResult, RecentRepository, Recipe,
  RecoveryRecord, ReflogEntry, RepoSnapshot,
} from '@/types/git'

type Activity = 'connect' | 'refresh' | 'plan' | 'rollback' | 'index' | 'reflog'
const pause = (milliseconds: number) => new Promise((resolve) => window.setTimeout(resolve, milliseconds))

export function useWorkbench() {
  const bridge = window.loomGit
  const [snapshot, setSnapshot] = useState(bridge ? null : demoSnapshot)
  const [recoveries, setRecoveries] = useState<RecoveryRecord[]>(bridge ? [] : demoRecovery)
  const [recent, setRecent] = useState<RecentRepository[]>([])
  const [diagnosis, setDiagnosis] = useState<Diagnosis | null>(null)
  const [toast, setToast] = useState<{ title: string; message: string } | null>(null)
  const [activity, setActivity] = useState<Activity | null>(null)
  const [activeStep, setActiveStep] = useState(-1)
  const [runningPlan, setRunningPlan] = useState<Recipe | null>(null)
  const [progressLine, setProgressLine] = useState('')
  const [reflog, setReflog] = useState<ReflogEntry[] | null>(null)
  const working = useRef<Activity | null>(null)
  const demoSnapshots = useRef(new Map<string, RepoSnapshot>())
  const demoRecordId = useRef(0)

  const notify = (title: string, message = '') => setToast({ title, message })
  useEffect(() => {
    if (!toast) return
    const timeout = window.setTimeout(() => setToast(null), 5500)
    return () => window.clearTimeout(timeout)
  }, [toast])

  useEffect(() => bridge?.onProgress((line) => {
    if (!working.current) return
    setProgressLine(line)
    if (working.current === 'plan' && line.startsWith('准备执行')) setActiveStep((step) => step + 1)
  }), [bridge])

  useEffect(() => {
    if (!bridge) return
    let current = true
    void bridge.listRecent().then((result) => {
      if (current && Array.isArray(result)) setRecent(result)
    }).catch(() => {})
    return () => { current = false }
  }, [bridge])

  function errorMessage(error: unknown) {
    return error instanceof Error ? error.message : String(error)
  }

  function showError(result: GitExecutionResult) {
    setDiagnosis(result.diagnosis ?? diagnoseGitError(result.message))
    notify(result.message, result.warning)
  }

  async function task<T>(kind: Activity, work: () => Promise<T>): Promise<T | undefined> {
    if (working.current) return
    working.current = kind
    setActivity(kind)
    try { return await work() }
    catch (error) { showError({ ok: false, message: errorMessage(error) }) }
    finally {
      working.current = null
      setActivity(null)
    }
  }

  async function loadRecovery(path: string, fallback?: RecoveryRecord) {
    if (!bridge) return ''
    if (fallback) setRecoveries((records) => [fallback, ...records.filter((record) => record.id !== fallback.id)])
    try {
      const result = await bridge.listRecovery(path)
      if (Array.isArray(result)) {
        setRecoveries(fallback && !result.some((record) => record.id === fallback.id) ? [fallback, ...result] : result)
        return ''
      }
      return result.diagnosis?.evidence || result.message
    } catch (error) { return errorMessage(error) }
  }

  async function connect(action: () => Promise<GitExecutionResult>) {
    return task('connect', async () => {
      const result = await action()
      const next = result.snapshot
      if (!result.ok || !next) {
        showError(result)
        return result
      }
      setSnapshot(next)
      setReflog(null)
      setRecoveries([])
      setRecent((entries) => [{ name: next.name, path: next.path }, ...entries.filter((entry) => entry.path !== next.path)].slice(0, 8))
      const historyError = await loadRecovery(next.path)
      notify(result.message, [result.warning, historyError].filter(Boolean).join(' '))
      return result
    })
  }

  async function refresh() {
    if (!snapshot) return
    return task('refresh', async () => {
      if (!bridge) {
        setSnapshot(demoSnapshot)
        setRecoveries(demoRecovery)
        demoSnapshots.current.clear()
        notify('已重新载入演示仓库')
        return
      }
      const result = await bridge.refresh(snapshot.path)
      if (result.ok && result.snapshot) {
        setSnapshot(result.snapshot)
        const historyError = await loadRecovery(result.snapshot.path)
        notify(result.message, historyError)
      } else showError(result)
    })
  }

  async function updateCredential(request: CredentialRequest) {
    if (!bridge || !snapshot) return '请先打开本地仓库。'
    const result = await task('connect', async () => {
      const result = await bridge.updateCredential(snapshot.path, request)
      if (result.ok) notify(result.message, result.warning)
      return result
    })
    return result?.ok ? '' : result?.diagnosis?.evidence || result?.message || '凭据更新未完成。'
  }

  async function execute(plan: Recipe, confirmed: boolean, expected: RepoSnapshot) {
    return task('plan', async () => {
      setActiveStep(-1)
      setRunningPlan(plan)
      setProgressLine('')
      if (!bridge) {
        for (const [index, step] of plan.steps.entries()) {
          setActiveStep(index)
          setProgressLine(step.command)
          await pause(260)
        }
        const next = simulatePlan(expected, plan.steps)
        setSnapshot(next)
        if (plan.steps.some((step) => step.operation === 'reflog')) setReflog(demoReflog(next))
        if (plan.steps.some((step) => operationPolicy(step.operation).changesWorktree)) {
          const id = `demo-${++demoRecordId.current}`
          const record: RecoveryRecord = {
            id, repoPath: expected.path, title: plan.title, createdAt: new Date().toISOString(), preHead: expected.head,
            branch: expected.currentBranch, status: 'ready', commands: plan.steps.map((step) => step.command),
            summary: '已保存执行前的演示快照。',
          }
          demoSnapshots.current.set(id, expected)
          setRecoveries((records) => [record, ...records])
        }
        notify('演示组合已完成')
        return { ok: true, message: '演示组合已完成', snapshot: next }
      }
      const result = await bridge.executePlan(expected.path, plan.title, plan.steps,
        { rewrite: confirmed, destructive: confirmed }, checkoutFor(expected))
      if (result.snapshot) setSnapshot(result.snapshot)
      if (result.entries) setReflog(result.entries)
      const historyError = await loadRecovery(expected.path, result.warning ? result.recovery : undefined)
      const warning = [result.warning, historyError].filter(Boolean).join(' ')
      if (result.ok) notify('组合已完成', warning || result.message)
      else showError({ ...result, warning })
      return result
    })
  }

  async function rollback(record: RecoveryRecord, expected: RepoSnapshot) {
    return task('rollback', async () => {
      if (!bridge) {
        const previous = demoSnapshots.current.get(record.id)
        if (!previous) return { ok: false, message: '这条演示记录没有保存快照。' }
        setSnapshot(previous)
        setRecoveries((records) => records.map((item) => item.id === record.id ? { ...item, status: 'completed' } : item))
        demoSnapshots.current.delete(record.id)
        notify('已恢复演示快照')
        return { ok: true, message: '已恢复演示快照', snapshot: previous }
      }
      const result = await bridge.rollback(expected.path, record.id, checkoutFor(expected))
      if (result.snapshot) setSnapshot(result.snapshot)
      const historyError = await loadRecovery(expected.path, result.warning ? result.recovery : undefined)
      const warning = [result.warning, historyError].filter(Boolean).join(' ')
      if (result.ok) notify('回滚完成', warning || result.message)
      else showError({ ...result, warning })
      return result
    })
  }

  async function changeIndex(filePath: string, action: 'stage' | 'unstage') {
    if (!snapshot) return
    return task('index', async () => {
      if (!bridge) {
        setSnapshot({
          ...snapshot,
          files: snapshot.files.flatMap((file) => {
            if (file.path !== filePath) return [file]
            if (action === 'stage') return [{ ...file, index: file.index === '?' ? 'A' : file.workingDir, workingDir: ' ' }]
            return [{ ...file, index: file.index === 'A' ? '?' : ' ', workingDir: file.index === 'A' ? '?' : file.workingDir === ' ' ? file.index : file.workingDir }]
          }),
        })
        return
      }
      const result = await bridge.changeIndex(snapshot.path, filePath, action, checkoutFor(snapshot))
      if (result.snapshot) setSnapshot(result.snapshot)
      if (!result.ok) showError(result)
    })
  }

  async function readReflog() {
    if (!snapshot) return
    return task('reflog', async () => {
      if (!bridge) setReflog(demoReflog(snapshot))
      else {
        const result = await bridge.readReflog(snapshot.path)
        if (result.ok) setReflog(result.entries ?? [])
        else showError(result)
      }
    })
  }

  const inspectDiff = useCallback(async (request: DiffRequest): Promise<DiffResult> => {
    if (!snapshot) return { ok: false, message: '请先打开仓库。' }
    if (!bridge) return { ok: true, message: '', text: demoDiff(request) }
    return bridge.inspectDiff(snapshot.path, request)
  }, [bridge, snapshot])

  function planIssue(plan: Recipe) {
    const issue = validatePlan(plan.steps)
    if (issue || !snapshot) return issue
    if (!snapshot.remotes.length && plan.steps.some((step) => ['fetch', 'push'].includes(step.operation))) return '当前仓库尚未配置远程。'
    if (plan.steps.some((step) => step.operation === 'push' && step.params?.forceWithLease)) {
      if (plan.steps.some((step) => step.operation === 'switch' || step.operation === 'branch')) return '带租约推送需要在组合开始时核对当前分支。'
      if (!snapshot.upstream?.head || snapshot.upstream.remote === '.') return '带租约推送需要已知的远程上游提交。请先获取远程引用。'
      if (plan.steps.some((step) => step.operation === 'push' && step.params?.forceWithLease && step.params.remote && step.params.remote !== snapshot.upstream?.remote)) {
        return '带租约推送需要选择当前分支的上游远程。'
      }
    }
    if ((snapshot.operationInProgress || snapshot.hasConflicts) &&
      plan.steps.some((step) => operationPolicy(step.operation).changesWorktree)) return '请先处理进行中的 Git 操作或未合并文件。'
    return ''
  }

  return {
    snapshot, recoveries, recent, diagnosis, toast, activity, runningPlan, activeStep, progressLine, reflog, planIssue,
    clearToast: () => setToast(null), closeReflog: () => setReflog(null), analyze: (text: string) => setDiagnosis(diagnoseGitError(text)), notify,
    openRepository: (path: string) => bridge && connect(() => bridge.openRepository(path)),
    cloneRepository: (request: CloneRequest) => bridge && connect(() => bridge.cloneRepository(request)),
    refresh, execute, rollback, changeIndex, readReflog, inspectDiff, updateCredential,
    hasDemoRecovery: (id: string) => demoSnapshots.current.has(id),
  }
}
