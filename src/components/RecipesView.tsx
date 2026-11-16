import type { CSSProperties } from 'react'
import { ArrowRight, Check } from 'lucide-react'
import { RiskBadge } from '@/components/PlanInspector'
import { useOperationPreview } from '@/components/OperationPreview'
import { operationMap, recipes } from '@/data/git-data'
import type { OperationId } from '@/types/git'

interface RecipesViewProps {
  onOpenRecipe: (recipeId: string) => void
}

export function RecipesView({ onOpenRecipe }: RecipesViewProps) {
  const { bindPreview } = useOperationPreview()
  return (
    <div className="recipes-view view-enter">
      <header className="view-heading recipe-view-heading">
        <div><h1>操作组合</h1><p>选择目标，核对步骤与参数后执行。</p></div>
      </header>
      <div className="recipe-list">
        {recipes.map((recipe) => (
          <article className="recipe-row" key={recipe.id}>
            <div className="recipe-main">
              <div className="recipe-title-line"><span className="recipe-need">{recipe.need}</span><RiskBadge risk={recipe.risk} /></div>
              <h2>{recipe.title}</h2>
              <p>{recipe.description}</p>
              <div className="recipe-sequence">
                {recipe.steps.map((step, stepIndex) => {
                  const operation: OperationId = step.operation
                  return (
                    <span key={step.id}>
                      <button type="button" {...bindPreview(operation)} onClick={() => onOpenRecipe(recipe.id)} style={{ '--step-color': operationMap[operation].color } as CSSProperties}>{operationMap[operation].english}</button>
                      {stepIndex < recipe.steps.length - 1 && <ArrowRight />}
                    </span>
                  )
                })}
              </div>
              <div className="recipe-outcome"><Check />{recipe.outcome}</div>
            </div>
            <button type="button" className="recipe-open" onClick={() => onOpenRecipe(recipe.id)}>核对组合<ArrowRight /></button>
          </article>
        ))}
      </div>
    </div>
  )
}
