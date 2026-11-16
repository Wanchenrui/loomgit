import { createContext, useCallback, useContext, useEffect, useMemo, useState, type FocusEvent, type MouseEvent, type ReactNode } from 'react'
import { Box, ShieldCheck, TriangleAlert } from 'lucide-react'
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { SceneLoader } from '@/components/SceneLoader'
import { operationMap } from '@/data/git-data'
import type { OperationId } from '@/types/git'

interface AnchorRect {
  top: number
  left: number
  right: number
  bottom: number
}

interface PreviewState {
  operation: OperationId
  anchor: AnchorRect
}

interface PreviewContextValue {
  bindPreview: (operation: OperationId) => {
    onMouseEnter: (event: MouseEvent<HTMLElement>) => void
    onMouseLeave: () => void
    onFocus: (event: FocusEvent<HTMLElement>) => void
    onBlur: () => void
  }
  openPreview: (operation: OperationId) => void
}

const PreviewContext = createContext<PreviewContextValue | null>(null)

export function OperationPreviewProvider({ children }: { children: ReactNode }) {
  const [preview, setPreview] = useState<PreviewState | null>(null)
  const [pinned, setPinned] = useState<OperationId | null>(null)

  const show = useCallback((operation: OperationId, element: HTMLElement) => {
    if (window.matchMedia('(hover: none)').matches || window.innerWidth < 768) return
    const rect = element.getBoundingClientRect()
    setPreview({ operation, anchor: { top: rect.top, left: rect.left, right: rect.right, bottom: rect.bottom } })
  }, [])
  const hide = useCallback(() => setPreview(null), [])
  const openPreview = useCallback((operation: OperationId) => { setPreview(null); setPinned(operation) }, [])
  const bindPreview = useCallback((operation: OperationId) => ({
    onMouseEnter: (event: MouseEvent<HTMLElement>) => show(operation, event.currentTarget),
    onMouseLeave: hide,
    onFocus: (event: FocusEvent<HTMLElement>) => show(operation, event.currentTarget),
    onBlur: hide,
  }), [hide, show])
  const value = useMemo(() => ({ bindPreview, openPreview }), [bindPreview, openPreview])

  useEffect(() => {
    function keydown(event: KeyboardEvent) { if (event.key === 'Escape') hide() }
    window.addEventListener('resize', hide)
    window.addEventListener('scroll', hide, true)
    window.addEventListener('keydown', keydown)
    return () => {
      window.removeEventListener('resize', hide)
      window.removeEventListener('scroll', hide, true)
      window.removeEventListener('keydown', keydown)
    }
  }, [hide])

  const floating = preview ? (() => {
    const width = Math.min(372, window.innerWidth - 32)
    const left = preview.anchor.right + 14 + width < window.innerWidth
      ? preview.anchor.right + 14
      : Math.max(16, preview.anchor.left - width - 14)
    const top = Math.max(16, Math.min(window.innerHeight - 296, preview.anchor.top - 36))
    return { width, left, top }
  })() : null
  const definition = preview ? operationMap[preview.operation] : null

  return (
    <PreviewContext.Provider value={value}>
      {children}
      {preview && floating && definition && !pinned && (
        <aside className="floating-preview" style={{ left: floating.left, top: floating.top, width: floating.width }} aria-live="polite">
          <div className="floating-preview-head">
            <span className="operation-dot" style={{ backgroundColor: definition.color }} />
            <strong>{definition.english}</strong>
          </div>
          <SceneLoader operation={preview.operation} />
          <p>{definition.mechanism}</p>
          <div className={`risk-note risk-${definition.risk}`}>
            {definition.risk === 'safe' ? <ShieldCheck /> : <TriangleAlert />}
            <span>{definition.risk === 'safe' ? '低风险的语义演示' : definition.risk === 'caution' ? '执行前需要核对上下文' : '会改写引用或历史，需确认'}</span>
          </div>
        </aside>
      )}
      <Dialog open={pinned !== null} onOpenChange={(open) => !open && setPinned(null)}>
        <DialogContent className="preview-dialog">
          {pinned && (
            <>
              <DialogHeader>
                <div className="dialog-operation-label"><Box /> 3D 操作语义</div>
                <DialogTitle>{operationMap[pinned].label} · {operationMap[pinned].english}</DialogTitle>
                <DialogDescription>{operationMap[pinned].summary}</DialogDescription>
              </DialogHeader>
              <SceneLoader operation={pinned} className="preview-dialog-scene" />
              <div className="preview-explanation">
                <span>命令实际作用</span>
                <p>{operationMap[pinned].mechanism}</p>
                <code>{operationMap[pinned].command}</code>
              </div>
            </>
          )}
        </DialogContent>
      </Dialog>
    </PreviewContext.Provider>
  )
}

export function useOperationPreview() {
  const context = useContext(PreviewContext)
  if (!context) throw new Error('useOperationPreview must be used inside OperationPreviewProvider')
  return context
}
