import { useEffect, useRef, useState, type CSSProperties } from 'react'
import {
  Activity, ArchiveRestore, Check, ChevronDown, Cloud, CloudDownload, FolderOpen, GitBranch,
  LayoutDashboard, LibraryBig, Menu, Plus, RefreshCw, Search, Settings2, Sparkles, Waypoints, X, type LucideIcon,
} from 'lucide-react'
import { OperationPreviewProvider } from '@/components/OperationPreview'
import { PlanInspector } from '@/components/PlanInspector'
import { WorkspaceView } from '@/components/WorkspaceView'
import { OperationsView } from '@/components/OperationsView'
import { RecipesView } from '@/components/RecipesView'
import { DiagnosticsView } from '@/components/DiagnosticsView'
import { RecoveryView } from '@/components/RecoveryView'
import { ConnectDialog } from '@/components/ConnectDialog'
import { CommandPalette } from '@/components/CommandPalette'
import { SettingsPanel } from '@/components/SettingsPanel'
import { Dialog, DialogTrigger } from '@/components/ui/dialog'
import { DiffDialog, ExecutionDialog, ReflogDialog, RollbackDialog, type DiffTarget } from '@/components/WorkbenchDialogs'
import { useWorkbench } from '@/hooks/use-workbench'
import { useAppearance } from '@/hooks/use-appearance'
import { useUpdates } from '@/hooks/use-updates'
import { makeStep, recipeDraft, resolveDraft, type Draft } from '@/lib/plans'
import { MAX_PLAN_STEPS } from '../shared/plan.mjs'
import type { CloneRequest, CommitNode, GitExecutionResult, OperationId, PlanStep, Recipe, RecoveryRecord, RepoSnapshot, ViewId } from '@/types/git'

const navItems: Array<{ id: ViewId; label: string; icon: LucideIcon }> = [
  { id: 'workspace', label: '工作台', icon: LayoutDashboard },
  { id: 'operations', label: '操作库', icon: LibraryBig },
  { id: 'recipes', label: '智能组合', icon: Sparkles },
  { id: 'diagnostics', label: '诊断中心', icon: Activity },
  { id: 'recovery', label: '恢复记录', icon: ArchiveRestore },
]

export default function App() {
  return <OperationPreviewProvider><GitWorkbench /></OperationPreviewProvider>
}

function GitWorkbench() {
  const workbench = useWorkbench()
  const appearance = useAppearance()
  const updates = useUpdates()
  const { snapshot, activity, diagnosis, recent, recoveries } = workbench
  const busy = Boolean(activity)
  const [view, setView] = useState<ViewId>('workspace')
  const [draft, setDraft] = useState<Draft>(() => snapshot ? recipeDraft('start-feature', snapshot) : { steps: [] })
  const [selectedOperation, setSelectedOperation] = useState<OperationId>('fetch')
  const [selectedCommitHash, setSelectedCommitHash] = useState<string | null>(null)
  const [connectOpen, setConnectOpen] = useState(false)
  const [searchOpen, setSearchOpen] = useState(false)
  const [settingsOpen, setSettingsOpen] = useState(false)
  const [mobileMenuOpen, setMobileMenuOpen] = useState(false)
  const [confirmation, setConfirmation] = useState<{ plan: Recipe; snapshot: RepoSnapshot } | null>(null)
  const [rollbackTarget, setRollbackTarget] = useState<RecoveryRecord | null>(null)
  const [diffTarget, setDiffTarget] = useState<DiffTarget | null>(null)
  const [draftIssue, setDraftIssue] = useState('')
  const revealPlan = useRef(false)
  const selectedCommit = snapshot?.commits.find((commit) => commit.hash === selectedCommitHash) ?? null
  const plan = snapshot && resolveDraft(draft, snapshot)
  const planBusy = activity === 'plan'

  useEffect(() => {
    function keydown(event: KeyboardEvent) {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'k') {
        event.preventDefault()
        if (!busy && !settingsOpen && !connectOpen && !confirmation && !rollbackTarget && !diffTarget && !workbench.reflog) setSearchOpen(true)
      }
    }
    window.addEventListener('keydown', keydown)
    return () => window.removeEventListener('keydown', keydown)
  }, [busy, settingsOpen, connectOpen, confirmation, rollbackTarget, diffTarget, workbench.reflog])

  useEffect(() => {
    if (view !== 'workspace' || !revealPlan.current) return
    revealPlan.current = false
    document.querySelector('.plan-inspector')?.scrollIntoView({ block: 'nearest' })
  }, [draft, view])

  function navigate(target: ViewId) {
    setView(target)
    setSelectedCommitHash(null)
    setMobileMenuOpen(false)
  }

  function editDraft(next: Draft) {
    setDraft(next)
    setDraftIssue('')
  }

  function openDraft(next: Draft, reveal = true) {
    revealPlan.current = reveal
    editDraft(next)
    if (next.steps[0]) setSelectedOperation(next.steps[0].operation)
    navigate('workspace')
  }

  function selectRecipe(id: string) {
    if (busy) return
    if (id === 'recover-local' && snapshot) void workbench.readReflog()
    else if (snapshot) openDraft(recipeDraft(id, snapshot))
    else setConnectOpen(true)
  }

  function applyOperation(operation: OperationId, params?: PlanStep['params']) {
    if (busy) return
    if (!snapshot) { setConnectOpen(true); return }
    if (operation === 'reflog') { void workbench.readReflog(); return }
    openDraft({ steps: [makeStep(operation, snapshot, params)] })
  }

  function addOperation(operation: OperationId) {
    if (busy) return
    if (!snapshot) { setConnectOpen(true); return }
    if (draft.steps.length >= MAX_PLAN_STEPS) { workbench.notify(`组合最多包含 ${MAX_PLAN_STEPS} 步`); return }
    revealPlan.current = true
    editDraft({ steps: [...draft.steps, makeStep(operation, snapshot)] })
    setSelectedOperation(operation)
    navigate('workspace')
  }

  function updateStep(id: string, params: NonNullable<PlanStep['params']>) {
    editDraft({ ...draft, steps: draft.steps.map((step) => step.id === id ? { ...step, params: { ...step.params, ...params } } : step) })
  }

  function requestExecution(next: Recipe) {
    if (!snapshot || busy) return
    const issue = workbench.planIssue(next)
    if (issue) { setDraftIssue(issue); workbench.notify(issue); return }
    if (next.risk !== 'safe') setConfirmation({ plan: next, snapshot })
    else void runPlan(next, snapshot, false)
  }

  async function runPlan(next: Recipe, expected: RepoSnapshot, confirmed: boolean) {
    setConfirmation(null)
    setSelectedCommitHash(null)
    const result = await workbench.execute(next, confirmed, expected)
    if (result && !result.ok) setView('diagnostics')
  }

  function openConnect() {
    if (!busy) {
      setMobileMenuOpen(false)
      setConnectOpen(true)
    }
  }

  function finishConnection(result: GitExecutionResult | undefined) {
    if (!result?.ok || !result.snapshot) return result?.diagnosis?.evidence || result?.warning || result?.message || '连接未完成，请检查目录或远程地址。'
    openDraft({ steps: [] }, false)
    setConnectOpen(false)
    return ''
  }

  async function openRepository(path: string) {
    return finishConnection(await workbench.openRepository(path))
  }

  async function cloneRepository(request: CloneRequest) {
    return finishConnection(await workbench.cloneRepository(request))
  }

  function quickFetch() {
    if (!snapshot) return
    setMobileMenuOpen(false)
    const next = resolveDraft({ title: '获取远程引用', steps: [makeStep('fetch', snapshot)] }, snapshot)
    if (!snapshot.defaultRemote) {
      openDraft({ title: next.title, steps: next.steps })
      return
    }
    requestExecution(next)
  }

  function commitAction(operation: 'revert' | 'cherry-pick' | 'recovery', commit: CommitNode) {
    applyOperation(operation, { target: commit.hash })
  }

  async function confirmRollback() {
    if (!rollbackTarget || !snapshot || busy) return
    const result = await workbench.rollback(rollbackTarget, snapshot)
    setRollbackTarget(null)
    if (result && !result.ok) setView('diagnostics')
  }

  const repoLabel = snapshot?.name || '打开仓库'
  const currentBranch = snapshot?.detached ? '游离 HEAD' : snapshot?.currentBranch
  const planRunning = planBusy ? workbench.runningPlan : null
  const updateAvailable = updates.update && ['available', 'ready'].includes(updates.update.status)
  const wallpaper = appearance.skin === 'custom' && appearance.imageUrl
  const nav = (mobile: boolean) => navItems.map((item) => (
    <button type="button" key={item.id} className={view === item.id ? 'active' : ''} aria-current={view === item.id ? 'page' : undefined} onClick={() => navigate(item.id)}>
      <item.icon /><span>{item.label}</span>{!mobile && item.id === 'recovery' && recoveries.length > 0 && <small>{recoveries.length}</small>}
    </button>
  ))

  return (
    <Dialog open={settingsOpen} onOpenChange={setSettingsOpen} modal={false}>
    <div className={`app-shell${wallpaper ? ' has-wallpaper' : ''}`} style={wallpaper ? { '--wallpaper': `url("${wallpaper}")` } as CSSProperties : undefined}>
      <aside className="desktop-sidebar">
        <button type="button" className="brand" onClick={() => navigate('workspace')} aria-label="LoomGit 织仓首页">
          <span className="brand-mark"><Waypoints /></span><span><strong>LoomGit</strong><small>织仓</small></span>
        </button>
        <button type="button" className="repo-switcher" onClick={openConnect} disabled={busy}>
          <span className="repo-glyph"><GitBranch /></span><span><small>{snapshot?.isDemo ? '演示仓库' : '本地工作区'}</small><strong>{repoLabel}</strong></span><ChevronDown />
        </button>
        <nav className="primary-nav" aria-label="主导航">{nav(false)}</nav>
        {snapshot && <div className="sidebar-branches">
          <div className="nav-label"><span>本地分支</span><button type="button" onClick={() => applyOperation('branch')} disabled={busy} aria-label="创建分支"><Plus /></button></div>
          {snapshot.branches.filter((branch) => !branch.remote).map((branch) => (
            <button type="button" key={branch.name} title={branch.name} className={branch.current ? 'current' : ''} disabled={busy} onClick={() => {
              if (branch.current) { navigate('workspace'); setSelectedCommitHash(snapshot.head) }
              else applyOperation('switch', { branch: branch.name })
            }}><GitBranch /><span>{branch.name}</span>{branch.current && <i />}</button>
          ))}
        </div>}
        <button type="button" className="new-plan-button" disabled={busy} onClick={() => snapshot ? openDraft({ steps: [] }) : openConnect()}><Plus />新建操作组合</button>
      </aside>

      <div className="app-main-column">
        <header className="topbar">
          <div className="topbar-left">
            <button type="button" className="mobile-menu-button" onClick={() => setMobileMenuOpen((open) => !open)} aria-label="仓库菜单" aria-expanded={mobileMenuOpen}><Menu /></button>
            <button type="button" className="mobile-brand" onClick={() => navigate('workspace')}><Waypoints /><strong>LoomGit</strong></button>
            <button type="button" className="topbar-repo" onClick={openConnect} disabled={busy} title={snapshot?.path}><GitBranch /><span>{repoLabel}</span>{currentBranch && <><small>/</small><strong>{currentBranch}</strong></>}<ChevronDown /></button>
            <span className={`mode-badge ${snapshot && !snapshot.isDemo ? 'is-live' : ''}`}><i />{snapshot?.isDemo ? '交互预览' : snapshot ? '桌面已连接' : '桌面工作台'}</span>
          </div>
          <div className="topbar-actions">
            <button type="button" className="global-search" disabled={busy} onClick={() => setSearchOpen(true)}><Search /><span>搜索操作或需求</span><kbd>Ctrl K</kbd></button>
            <button type="button" className="icon-button refresh-button" disabled={busy || !snapshot} onClick={() => void workbench.refresh()} aria-label="刷新仓库快照" title="刷新仓库快照"><RefreshCw className={activity === 'refresh' ? 'spin' : ''} /></button>
            <DialogTrigger asChild>
              <button type="button" className={`icon-button settings-button${updateAvailable ? ' has-update' : ''}`}
                aria-label={updateAvailable ? '设置，有可用更新' : '设置'} title={updateAvailable ? `可更新至 ${updates.update?.version}` : '设置'}>
                <Settings2 />
              </button>
            </DialogTrigger>
            <button type="button" className="secondary-button fetch-button" disabled={busy || !snapshot?.remotes.length} onClick={quickFetch}><CloudDownload /><span>获取</span></button>
            <button type="button" className="primary-button connect-button" disabled={busy} onClick={openConnect}><Cloud /><span>{snapshot && !snapshot.isDemo ? '仓库连接' : '连接仓库'}</span></button>
          </div>
        </header>
        {mobileMenuOpen && (
          <div className="mobile-menu-popover">
            <div><strong>{repoLabel}</strong><small>{currentBranch}</small></div>
            <button type="button" onClick={openConnect} disabled={busy}><Cloud />仓库连接</button>
            <button type="button" disabled={busy || !snapshot} onClick={() => { setMobileMenuOpen(false); void workbench.refresh() }}><RefreshCw />刷新快照</button>
            <button type="button" disabled={busy || !snapshot?.remotes.length} onClick={quickFetch}><CloudDownload />获取远程</button>
            {snapshot && <button type="button" disabled={busy} onClick={() => openDraft({ steps: [] })}><Plus />新建组合</button>}
          </div>
        )}

        <main className="app-content">
          {view === 'workspace' && (snapshot && plan ? (
            <WorkspaceView
              key={snapshot.path}
              snapshot={snapshot}
              busy={busy}
              selectedCommit={selectedCommit}
              onSelectCommit={(commit) => setSelectedCommitHash(commit?.hash ?? null)}
              onDiff={setDiffTarget}
              onIndex={(file, action) => void workbench.changeIndex(file, action)}
              onCommitAction={commitAction}
              onCommitChanges={(stagedOnly) => openDraft({ title: stagedOnly ? '提交已暂存文件' : '提交全部变更', steps: [makeStep('commit', snapshot, { stagedOnly })] })}
            >
              <PlanInspector
                plan={plan}
                custom={!draft.recipeId}
                snapshot={snapshot}
                issue={draftIssue}
                selectedOperation={selectedOperation}
                onSelectOperation={setSelectedOperation}
                onExecute={() => requestExecution(plan)}
                onBrowse={() => navigate('operations')}
                onCustomize={() => editDraft({ steps: draft.steps })}
                onUpdateStep={updateStep}
                onRemoveStep={(index) => editDraft({ steps: draft.steps.filter((_, stepIndex) => stepIndex !== index) })}
                onMoveStep={(index, direction) => {
                  const steps = [...draft.steps]
                  const [step] = steps.splice(index, 1)
                  steps.splice(index + direction, 0, step)
                  editDraft({ steps })
                }}
                busy={busy}
              />
            </WorkspaceView>
          ) : (
            <section className="welcome-panel">
              <FolderOpen /><h1>打开 Git 工作区</h1>
              <p>打开已有仓库或克隆远程仓库，开始查看提交和文件变更。</p>
              <button type="button" className="primary-button" disabled={busy} onClick={openConnect}><Cloud />连接仓库</button>
              {recent.length > 0 && <div className="recent-list"><h2>最近打开</h2>{recent.map((entry) => (
                <button key={entry.path} type="button" disabled={busy} onClick={() => {
                  void openRepository(entry.path).then((error) => { if (error) workbench.notify('无法打开仓库', error) })
                }}><FolderOpen /><span><strong>{entry.name}</strong><small>{entry.path}</small></span></button>
              ))}</div>}
            </section>
          ))}
          {view === 'operations' && <OperationsView busy={busy} selectedOperation={selectedOperation} onSelectOperation={setSelectedOperation} onAddOperation={addOperation} onReflog={() => applyOperation('reflog')} />}
          {view === 'recipes' && <RecipesView onOpenRecipe={selectRecipe} />}
          {view === 'diagnostics' && <DiagnosticsView diagnosis={diagnosis} onAnalyze={workbench.analyze} onApplyRecipe={selectRecipe} onApplyOperation={applyOperation} />}
          {view === 'recovery' && <RecoveryView
            records={recoveries}
            busy={busy}
            demo={Boolean(snapshot?.isDemo)}
            canRestoreDemo={workbench.hasDemoRecovery}
            onRollback={setRollbackTarget}
            onRescue={(target) => applyOperation('recovery', { target })}
            onReflog={() => { if (snapshot) void workbench.readReflog(); else openConnect() }}
          />}
        </main>
      </div>

      <nav className="mobile-bottom-nav" aria-label="移动端主导航">{nav(true)}</nav>
      <ConnectDialog open={connectOpen} onOpenChange={setConnectOpen} onClone={cloneRepository} onOpenRepository={openRepository}
        onUpdateCredential={workbench.updateCredential} remotes={snapshot?.remotes ?? []} recent={recent} onExplore={() => navigate('recipes')} />
      <CommandPalette open={searchOpen} onOpenChange={setSearchOpen} onOperation={(operation) => { setSelectedOperation(operation); navigate('operations') }} onRecipe={selectRecipe} />
      {confirmation && <ExecutionDialog plan={confirmation.plan} snapshot={confirmation.snapshot} onClose={() => setConfirmation(null)} onConfirm={() => void runPlan(confirmation.plan, confirmation.snapshot, true)} />}
      {rollbackTarget && <RollbackDialog record={rollbackTarget} onClose={() => setRollbackTarget(null)} onConfirm={() => void confirmRollback()} busy={busy} demo={Boolean(snapshot?.isDemo)} />}
      {diffTarget && <DiffDialog target={diffTarget} loadDiff={workbench.inspectDiff} onClose={() => setDiffTarget(null)} />}
      {workbench.reflog && <ReflogDialog entries={workbench.reflog} onClose={workbench.closeReflog} onRescue={(entry) => { workbench.closeReflog(); applyOperation('recovery', { target: entry.hash }) }} />}
      {planRunning && <div className="activity-panel" role="status">
        <div><RefreshCw className="spin" /><strong>{planRunning.title}</strong><span>{workbench.activeStep < 0 ? '正在检查' : `${workbench.activeStep + 1} / ${planRunning.steps.length} 步`}</span></div>
        {workbench.progressLine && <code>{workbench.progressLine}</code>}
      </div>}
      {workbench.toast && <div className="toast-message" role="status"><span className="toast-icon"><Check /></span><div><strong>{workbench.toast.title}</strong>{workbench.toast.message && <p>{workbench.toast.message}</p>}</div><button type="button" onClick={workbench.clearToast} aria-label="关闭通知"><X /></button></div>}
    </div>
    <SettingsPanel appearance={appearance} updates={updates} gitBusy={busy} />
    </Dialog>
  )
}
