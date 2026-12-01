import type { Commit } from './types'

// All hosts share the lane allocation from the repository snapshot.
export function Graph({commits, selected, onSelect}: {commits: Commit[]; selected?: string; onSelect: (hash: string) => void}) {
  const positions = new Map(commits.map((node, index) => [node.hash, {lane: node.lane ?? 0, y: index * 38 + 19}]))
  const laneCount = Math.max(1, ...commits.map((node) => (node.lane ?? 0) + 1))
  const width = Math.min(126, Math.max(34, laneCount * 15 + 18))
  const x = (lane: number) => 11 + lane * Math.min(15, (width - 20) / Math.max(1, laneCount - 1))
  if (!commits.length) return <p className="lg-note">添加首个提交后，这里会显示提交关系。</p>
  return <div className="lg-history" aria-label="提交关系图">
    <svg aria-hidden="true" width={width} height={commits.length * 38}>
      {commits.flatMap((node) => node.parents.map((parent) => {
        const from = positions.get(node.hash)!
        const to = positions.get(parent)
        if (!to) return null
        const middle = (from.y + to.y) / 2
        return <path key={node.hash + parent} d={`M ${x(from.lane)} ${from.y} C ${x(from.lane)} ${middle}, ${x(to.lane)} ${middle}, ${x(to.lane)} ${to.y}`}/>
      }))}
      {commits.map((node) => { const pos = positions.get(node.hash)!
        return <circle key={node.hash} cx={x(pos.lane)} cy={pos.y} r={selected === node.hash ? 5 : 3.5} className={selected === node.hash ? 'is-active' : ''}/> })}
    </svg>
    {commits.map((node) => <button type="button" key={node.hash} aria-pressed={node.hash === selected} onClick={() => onSelect(node.hash)} style={{paddingLeft: width}}>
      <span>{node.message}</span><code>{node.shortHash}</code>
    </button>)}
  </div>
}
