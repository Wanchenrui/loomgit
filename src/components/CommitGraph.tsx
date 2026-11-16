import { useMemo, useState } from 'react'
import { GitBranch, GitMerge, UserRound } from 'lucide-react'
import type { CommitNode } from '@/types/git'

interface CommitGraphProps {
  commits: CommitNode[]
  selectedHash?: string
  onSelect: (commit: CommitNode) => void
}

const rowHeight = 82
const graphColor = (color: string) => `color-mix(in oklab, ${color}, var(--text-main) var(--accent-ink))`
const formatDate = new Intl.DateTimeFormat('zh-CN', { month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', hour12: false })

export function CommitGraph({ commits, selectedHash, onSelect }: CommitGraphProps) {
  const [hovered, setHovered] = useState<string | null>(null)
  const laneCount = Math.max(1, ...commits.map((commit) => commit.lane + 1))
  const graphWidth = Math.min(110, Math.max(60, laneCount * 18 + 22))
  const positions = useMemo(() => new Map(commits.map((commit, index) => [commit.hash, {
    x: 12 + commit.lane * Math.min(18, (graphWidth - 30) / laneCount), y: index * rowHeight + rowHeight / 2,
  }])), [commits, graphWidth, laneCount])
  const activeHash = hovered || selectedHash
  const graphHeight = commits.length * rowHeight

  return (
    <section className="commit-graph" aria-label="仓库提交图">
      <header className="section-heading graph-heading">
        <h2>提交图</h2>
        {commits.length === 60 && <small>最近 60 条</small>}
      </header>
      {commits.length > 0 && <div className="commit-list">
        <svg className="commit-lines" width={graphWidth} height={graphHeight} viewBox={`0 0 ${graphWidth} ${graphHeight}`} aria-hidden="true">
          {commits.flatMap((commit) => commit.parents.map((parentHash) => {
            const from = positions.get(commit.hash)
            const to = positions.get(parentHash)
            if (!from || !to) return null
            const middle = (from.y + to.y) / 2
            return (
              <path
                key={`${commit.hash}-${parentHash}`}
                d={`M ${from.x} ${from.y} C ${from.x} ${middle}, ${to.x} ${middle}, ${to.x} ${to.y}`}
                fill="none"
                stroke={graphColor(commit.color)}
                strokeWidth={activeHash === commit.hash ? 3 : 2}
                strokeOpacity={activeHash && activeHash !== commit.hash ? 0.22 : 0.68}
              />
            )
          }))}
          {commits.map((commit) => {
            const position = positions.get(commit.hash)
            if (!position) return null
            const active = activeHash === commit.hash
            return (
              <g key={commit.hash} opacity={activeHash && !active ? 0.42 : 1}>
                {commit.refs.some((ref) => ref === 'HEAD') && <circle cx={position.x} cy={position.y} r="10" fill="none" stroke="var(--branch-yellow)" strokeWidth="1.5" strokeDasharray="3 3" />}
                <circle cx={position.x} cy={position.y} r={active ? 7 : 5.5} fill="var(--panel-bg)" stroke={graphColor(commit.color)} strokeWidth={active ? 4 : 3} />
                {commit.parents.length > 1 && <GitMerge x={position.x + 9} y={position.y - 6} width={12} height={12} color={graphColor(commit.color)} />}
              </g>
            )
          })}
        </svg>
        <div className="commit-rows">
          {commits.map((commit) => (
            <button
              type="button"
              className={`commit-row ${selectedHash === commit.hash ? 'is-selected' : ''}`}
              key={commit.hash}
              style={{ gridTemplateColumns: `${graphWidth}px minmax(0, 1fr)`, height: rowHeight }}
              onClick={() => onSelect(commit)}
              onMouseEnter={() => setHovered(commit.hash)}
              onMouseLeave={() => setHovered(null)}
              onFocus={() => setHovered(commit.hash)}
              onBlur={() => setHovered(null)}
              aria-label={`${commit.shortHash} ${commit.message}`}
            >
              <span className="commit-spacer" />
              <span className="commit-content">
                <span className="commit-message-line">
                  <strong>{commit.message || '无提交说明'}</strong>
                  {commit.date && <time dateTime={commit.date}>{formatDate.format(new Date(commit.date))}</time>}
                </span>
                <span className="commit-meta-line">
                  <code>{commit.shortHash}</code>
                  <span><UserRound />{commit.author}</span>
                  {commit.parents.length > 1 && <span><GitMerge />合并</span>}
                </span>
                {commit.refs.length > 0 && (
                  <span className="commit-refs">
                    {commit.refs.slice(0, 2).map((ref) => (
                      <span className={`commit-ref ${ref === 'HEAD' ? 'is-head' : ''}`} key={ref}>
                        <GitBranch />{ref}
                      </span>
                    ))}
                    {commit.refs.length > 2 && <span className="commit-ref-count">+{commit.refs.length - 2}</span>}
                  </span>
                )}
              </span>
            </button>
          ))}
        </div>
      </div>}
      {commits.length === 0 && <div className="empty-graph"><GitBranch />仓库还没有提交。</div>}
    </section>
  )
}
