import { operationMap, recipeMap } from '@/data/git-data'
import { planRisk, previewStep } from '../../shared/plan.mjs'
import type { Checkout, OperationId, PlanStep, Recipe, RepoSnapshot } from '@/types/git'

export interface Draft {
  title?: string
  recipeId?: string
  steps: PlanStep[]
}

let nextStepId = 0

export function checkoutFor(snapshot: RepoSnapshot): Checkout {
  const { head, currentBranch, detached, upstream } = snapshot
  return { head, currentBranch, detached, upstream }
}

export function makeStep(operation: OperationId, snapshot: RepoSnapshot, params: PlanStep['params'] = {}): PlanStep {
  const definition = operationMap[operation]
  const remote = snapshot.defaultRemote
  const base = snapshot.defaultBranch
  const remoteBase = snapshot.branches.some((branch) => branch.remote && branch.name === `${remote}/${base}`)
    ? `${remote}/${base}` : base
  const defaults: Partial<Record<OperationId, PlanStep['params']>> = {
    branch: { branch: 'feature/new-work' },
    switch: { branch: base },
    fetch: { remote: '' },
    push: { remote: '' },
    commit: { message: '', stagedOnly: false },
    stash: { message: 'LoomGit: paused work' },
    merge: { target: '' },
    rebase: { target: remoteBase },
    'reset-soft': { target: 'HEAD~1' },
    'reset-hard': { target: '' },
    'cherry-pick': { target: '' },
    revert: { target: '' },
    recovery: { branch: `loomgit/rescue-${Date.now().toString(36)}`, target: '' },
  }
  const step = {
    id: `step-${++nextStepId}`, operation, title: definition.label,
    explanation: definition.summary, params: { ...defaults[operation], ...params },
  }
  return { ...step, command: previewStep(step) }
}

export function recipeDraft(id: string, snapshot: RepoSnapshot): Draft {
  const steps = recipeMap[id].steps.map((step) => {
    const params = { ...step.params }
    if (step.operation === 'switch') params.branch = snapshot.defaultBranch
    if (step.operation === 'rebase') delete params.target
    if (step.operation === 'commit') params.message = ''
    if (step.operation === 'revert' || step.operation === 'recovery') params.target = ''
    if (step.operation === 'recovery') delete params.branch
    if (step.operation === 'merge') params.target = snapshot.currentBranch === snapshot.defaultBranch ? '' : snapshot.currentBranch
    if (step.operation === 'pull' && id === 'publish-work') params.skipWithoutUpstream = true
    return { ...makeStep(step.operation, snapshot, params), id: step.id, title: step.title, explanation: step.explanation }
  })
  return { recipeId: id, steps }
}

export function resolveDraft(draft: Draft, snapshot: RepoSnapshot): Recipe {
  const source = draft.recipeId ? recipeMap[draft.recipeId] : undefined
  const fallbackRemote = snapshot.remotes.some((remote) => remote.name === 'origin') ? 'origin' : snapshot.remotes.length === 1 ? snapshot.remotes[0].name : ''
  let branch = snapshot.currentBranch
  let upstream = snapshot.upstream
  const steps = draft.steps.map((step) => {
    const inferred = upstream?.remote === '.' && step.operation !== 'pull' ? '' : upstream?.remote
    const remote = String(step.params?.remote || inferred || fallbackRemote)
    const matchesUpstream = upstream?.remote === remote
    const pushRef = matchesUpstream ? upstream?.ref : `refs/heads/${branch}`
    const command = previewStep(step, {
      remote, pushRef, lease: matchesUpstream ? upstream?.head : undefined,
      pullRef: upstream?.ref, setUpstream: !upstream,
    })
    if (step.operation === 'switch' || step.operation === 'branch') {
      branch = String(step.params?.branch || '')
      const local = snapshot.branches.find((item) => !item.remote && item.name === branch)
      const tracking = snapshot.branches.find((item) => item.remote && item.name === `${snapshot.defaultRemote}/${branch}`)
      upstream = step.operation === 'branch' ? undefined : local?.upstream ??
        (!local && tracking ? { remote: snapshot.defaultRemote, ref: `refs/heads/${branch}`, head: '' } : undefined)
    }
    return { ...step, command }
  })
  return {
    id: source?.id ?? 'custom', title: draft.title ?? source?.title ?? '自定义操作组合',
    need: source?.need ?? '', description: source?.description ?? '', recommended: source?.recommended ?? false,
    context: source?.context ?? '', outcome: source?.outcome ?? '',
    rollback: source?.rollback ?? '本地改写前保存提交和暂存现场。',
    risk: planRisk(steps), steps,
  }
}
