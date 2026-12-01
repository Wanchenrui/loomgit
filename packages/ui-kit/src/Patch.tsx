import { Component, type ReactNode } from 'react'
import { DiffModeEnum, DiffView } from '@git-diff-view/react'
import '@git-diff-view/react/styles/diff-view-pure.css'

class RawFallback extends Component<{text: string; children: ReactNode}, {failed: boolean}> {
  state = {failed: false}
  static getDerivedStateFromError() { return {failed: true} }
  render() { return this.state.failed ? <pre className="lg-raw">{this.props.text}</pre> : this.props.children }
}

export default function Patch({name, text, split}: {name: string; text: string; split: boolean}) {
  const parts = text.split(/(?=^diff --(?:git|cc|combined) )/m).filter(Boolean)
  return <>{parts.map((patch, index) => {
    const path = /^\+\+\+ b\/(.+)$/m.exec(patch)?.[1] ?? /^--- a\/(.+)$/m.exec(patch)?.[1] ?? name
    return <div key={index} className="lg-patch">
      {parts.length > 1 && <h4>{path}</h4>}
      {/^@@ -/m.test(patch) ? <RawFallback text={patch}><DiffView data={{oldFile: {fileName: path}, newFile: {fileName: path}, hunks: [patch]}}
        diffViewMode={split ? DiffModeEnum.Split : DiffModeEnum.Unified} diffViewTheme={(document.body.classList.contains('vscode-light') || (!document.body.classList.contains('vscode-dark') && (document.documentElement.dataset.theme==='light' || document.documentElement.dataset.theme!=='dark' && matchMedia('(prefers-color-scheme: light)').matches))) ? 'light':'dark'} diffViewHighlight diffViewFontSize={13}/></RawFallback>
        : <pre className="lg-raw">{patch}</pre>}
    </div>
  })}</>
}
