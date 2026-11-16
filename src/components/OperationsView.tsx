import { useMemo, useState } from 'react'
import { Box, Plus, Search } from 'lucide-react'
import { SceneLoader } from '@/components/SceneLoader'
import { RiskBadge } from '@/components/PlanInspector'
import { useOperationPreview } from '@/components/OperationPreview'
import { operationMap, operations } from '@/data/git-data'
import type { OperationId } from '@/types/git'

interface OperationsViewProps {
  busy: boolean
  selectedOperation: OperationId
  onSelectOperation: (operation: OperationId) => void
  onAddOperation: (operation: OperationId) => void
  onReflog: () => void
}

const categories = ['全部', '同步', '提交', '分支', '整合', '恢复'] as const

export function OperationsView({ busy, selectedOperation, onSelectOperation, onAddOperation, onReflog }: OperationsViewProps) {
  const [query, setQuery] = useState('')
  const [category, setCategory] = useState<(typeof categories)[number]>('全部')
  const { bindPreview, openPreview } = useOperationPreview()
  const filtered = useMemo(() => operations.filter((operation) => {
    const matchesCategory = category === '全部' || operation.category === category
    const matchesQuery = `${operation.label} ${operation.english} ${operation.command}`.toLowerCase().includes(query.trim().toLowerCase())
    return matchesCategory && matchesQuery
  }), [category, query])
  const selected = operationMap[selectedOperation]

  return (
    <div className="operations-view view-enter">
      <section className="operation-catalog">
        <header className="view-heading">
          <div><h1>操作库</h1><p>选择操作查看说明，或加入当前组合。</p></div>
          <span className="count-badge">{filtered.length} / {operations.length}</span>
        </header>
        <div className="catalog-tools">
          <label className="catalog-search"><Search /><input aria-label="搜索 Git 操作" value={query} onChange={(event) => setQuery(event.target.value)} placeholder="搜索 Git 操作…" /></label>
          <div className="category-tabs" aria-label="操作分类">
            {categories.map((item) => <button type="button" aria-pressed={category === item} className={category === item ? 'active' : ''} key={item} onClick={() => setCategory(item)}>{item}</button>)}
          </div>
        </div>
        <div className="operation-rows">
          {filtered.map((operation) => (
            <article className={`operation-row ${selectedOperation === operation.id ? 'is-selected' : ''}`} key={operation.id}>
              <button type="button" className="operation-select" {...bindPreview(operation.id)} onClick={() => onSelectOperation(operation.id)}>
                <span className="operation-symbol" style={{ color: operation.color }}><Box /></span>
                <span className="operation-copy"><span><strong>{operation.label}</strong><small>{operation.english}</small></span><code>{operation.command}</code><p>{operation.summary}</p></span>
                <RiskBadge risk={operation.risk} />
              </button>
              <div className="operation-row-actions">
                <button type="button" onClick={() => openPreview(operation.id)} aria-label={`固定${operation.label}的 3D 演示`}><Box /><span>3D</span></button>
                <button type="button" disabled={busy} onClick={() => onAddOperation(operation.id)}><Plus /><span>加入组合</span></button>
              </div>
            </article>
          ))}
          {filtered.length === 0 && <div className="empty-state">没有匹配的操作，请调整分类或搜索词。</div>}
        </div>
      </section>
      <aside className="operation-detail">
        <div className="inspector-heading"><h2>{selected.english}</h2><RiskBadge risk={selected.risk} /></div>
        <SceneLoader operation={selectedOperation} className="catalog-scene" />
        <div className="detail-block"><span>这条命令实际做什么</span><p>{selected.mechanism}</p></div>
        <div className="detail-block"><span>完成后</span><p>{selected.result}</p></div>
        <div className="affect-tags">{selected.affects.map((affect) => <span key={affect}>{affect}</span>)}</div>
        <button type="button" className="primary-button full-button" disabled={busy} onClick={() => selectedOperation === 'reflog' ? onReflog() : onAddOperation(selectedOperation)}>
          {selectedOperation === 'reflog' ? '查看引用日志' : <><Plus />加入操作组合</>}
        </button>
      </aside>
    </div>
  )
}
