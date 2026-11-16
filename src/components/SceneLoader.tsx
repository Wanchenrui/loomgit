import { Component, lazy, Suspense, type ReactNode } from 'react'
import { operationMap } from '@/data/git-data'
import type { OperationId } from '@/types/git'

const OperationScene = lazy(() => import('@/components/OperationScene').then((module) => ({ default: module.OperationScene })))

interface SceneLoaderProps {
  operation: OperationId
  className?: string
}

class SceneBoundary extends Component<{ children: ReactNode; fallback: ReactNode }, { failed: boolean }> {
  state = { failed: false }
  static getDerivedStateFromError() { return { failed: true } }
  render() { return this.state.failed ? this.props.fallback : this.props.children }
}

export function SceneLoader({ operation, className = '' }: SceneLoaderProps) {
  return (
    <SceneBoundary key={operation} fallback={(
      <div className={`operation-scene scene-loading ${className}`} data-palette="dark">{operationMap[operation].result}</div>
    )}>
    <Suspense fallback={(
      <div className={`operation-scene scene-loading ${className}`} data-palette="dark" role="status" aria-label="正在加载三维操作演示">
        <span className="scene-loading-track" aria-hidden="true"><i /><i /><i /></span>
        <span>正在构建操作语义场景…</span>
      </div>
    )}>
      <OperationScene operation={operation} className={className} />
    </Suspense>
    </SceneBoundary>
  )
}
