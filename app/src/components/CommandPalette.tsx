import { useMemo, useState } from 'react'
import { ArrowRight, GitBranch, Search, Sparkles } from 'lucide-react'
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { operations, recipes } from '@/data/git-data'
import type { OperationId } from '@/types/git'

interface CommandPaletteProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  onOperation: (operation: OperationId) => void
  onRecipe: (recipeId: string) => void
}

export function CommandPalette({ open, onOpenChange, onOperation, onRecipe }: CommandPaletteProps) {
  const [query, setQuery] = useState('')
  const normalized = query.trim().toLowerCase()
  const filteredOperations = useMemo(() => operations.filter((operation) => `${operation.label} ${operation.english} ${operation.command}`.toLowerCase().includes(normalized)).slice(0, 6), [normalized])
  const filteredRecipes = useMemo(() => recipes.filter((recipe) => `${recipe.title} ${recipe.need}`.toLowerCase().includes(normalized)).slice(0, 4), [normalized])
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="command-dialog">
        <DialogHeader className="sr-only">
          <DialogTitle>搜索操作与命令组合</DialogTitle>
          <DialogDescription>按名称、场景或 Git 命令搜索</DialogDescription>
        </DialogHeader>
        <label className="command-search"><Search /><input autoFocus value={query} onChange={(event) => setQuery(event.target.value)} placeholder="搜索操作、场景或命令…" /></label>
        <div className="command-results">
          <span className="command-group-label">按需求推荐</span>
          {filteredRecipes.map((recipe) => (
            <button type="button" key={recipe.id} onClick={() => { onRecipe(recipe.id); onOpenChange(false) }}>
              <Sparkles /><span><strong>{recipe.title}</strong><small>{recipe.need}</small></span><ArrowRight />
            </button>
          ))}
          <span className="command-group-label">Git 操作</span>
          {filteredOperations.map((operation) => (
            <button type="button" key={operation.id} onClick={() => { onOperation(operation.id); onOpenChange(false) }}>
              <GitBranch style={{ color: operation.color }} /><span><strong>{operation.label}</strong><small>{operation.command}</small></span><ArrowRight />
            </button>
          ))}
          {filteredOperations.length === 0 && filteredRecipes.length === 0 && <p className="command-empty">没有匹配结果。试试“同步”、“撤销”或“rebase”。</p>}
        </div>
        <footer className="command-footer"><kbd>Ctrl K</kbd> 随时唤起搜索 <span>选择后先预览，不会立即执行</span></footer>
      </DialogContent>
    </Dialog>
  )
}
