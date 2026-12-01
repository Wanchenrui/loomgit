import type { OperationId, PlanStep, RiskLevel } from './types'

type PlanField = 'branch' | 'target' | 'message' | 'remote' | 'forceWithLease' | 'stagedOnly' | 'mainline' | 'amend' | 'signoff' | 'changeId' | 'gpgSign' | 'basketId'
interface CommandContext { remote?: string; pullRef?: string; pushRef?: string; lease?: string; setUpstream?: boolean }

export const MAX_PLAN_STEPS: number
export function operationPolicy(operation: OperationId): { risk: RiskLevel; changesWorktree?: boolean; clean?: boolean; fields: PlanField[] }
export function stepRisk(step: Pick<PlanStep, 'operation' | 'params'>): RiskLevel
export function planRisk(steps: PlanStep[]): RiskLevel
export function validatePlan(steps: PlanStep[]): string
export function stepCommands(step: Pick<PlanStep, 'operation' | 'params'>, context?: CommandContext): string[][]
export function formatCommand(args: string[]): string
export function previewStep(step: Pick<PlanStep, 'operation' | 'params'>, context?: CommandContext): string
