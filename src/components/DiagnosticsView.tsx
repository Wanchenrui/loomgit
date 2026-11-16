import { useState } from 'react'
import { ArrowRight, CircleAlert, FileSearch, Lightbulb, ScanSearch, ShieldAlert, Wrench } from 'lucide-react'
import { diagnosticExamples } from '@/lib/diagnostics'
import type { Diagnosis, OperationId } from '@/types/git'

interface DiagnosticsViewProps {
  diagnosis: Diagnosis | null
  onAnalyze: (text: string) => void
  onApplyRecipe: (recipeId: string) => void
  onApplyOperation: (operation: OperationId) => void
}

export function DiagnosticsView({ diagnosis, onAnalyze, onApplyRecipe, onApplyOperation }: DiagnosticsViewProps) {
  const [text, setText] = useState('')
  const analyzeExample = (exampleText: string) => { setText(exampleText); onAnalyze(exampleText) }
  return (
    <div className="diagnostics-view view-enter">
      <section className="diagnostic-input-panel">
        <header className="view-heading">
          <div><h1>诊断中心</h1><p>查看 Git 错误证据与对应的处理方法。</p></div>
        </header>
        <label className="error-input-label"><span><FileSearch />粘贴 Git 错误输出</span><textarea value={text} onChange={(event) => setText(event.target.value)} rows={9} spellCheck={false} /></label>
        <div className="diagnostic-input-actions"><span>授权头、令牌与 URL 内凭据会自动脱敏</span><button type="button" className="primary-button" onClick={() => onAnalyze(text)} disabled={!text.trim()}><ScanSearch />深入分析</button></div>
        <div className="example-errors">
          <span>常见现场</span>
          {diagnosticExamples.map((example) => <button type="button" key={example.id} onClick={() => analyzeExample(example.text)}><CircleAlert /><span><strong>{example.title}</strong><small>{example.context}</small></span><ArrowRight /></button>)}
        </div>
      </section>
      <section className="diagnostic-result" aria-live="polite">
        {diagnosis ? (
          <>
            <header className="diagnosis-header"><ShieldAlert /><div><span className="section-kicker">{diagnosis.code}</span><h2>{diagnosis.title}</h2></div></header>
            <p className="diagnosis-summary">{diagnosis.summary}</p>
            {diagnosis.causes.length > 0 && <div className="diagnosis-section"><h3><Lightbulb />可能原因</h3><ol>{diagnosis.causes.map((cause) => <li key={cause}>{cause}</li>)}</ol></div>}
            {diagnosis.suggestions.length > 0 && <div className="diagnosis-section"><h3><Wrench />处理方法</h3><div className="suggestion-list">{diagnosis.suggestions.map((suggestion) => (
              suggestion.recipeId || suggestion.operation ? <button type="button" key={suggestion.label} onClick={() => {
                if (suggestion.recipeId) onApplyRecipe(suggestion.recipeId)
                else if (suggestion.operation) onApplyOperation(suggestion.operation)
              }}><span><strong>{suggestion.label}</strong><small>{suggestion.detail}</small></span><ArrowRight /></button>
                : <p key={suggestion.label}>{suggestion.detail}</p>
            ))}</div></div>}
            <details className="evidence-details"><summary>查看脱敏后的原始证据</summary><pre>{diagnosis.evidence}</pre></details>
          </>
        ) : <div className="empty-state"><ScanSearch /><p>粘贴错误输出或执行一个组合，诊断结果会显示在这里。</p></div>}
      </section>
    </div>
  )
}
