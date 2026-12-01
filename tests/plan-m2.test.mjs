import assert from 'node:assert/strict'
import test from 'node:test'
import * as m1 from '../app/shared/plan.mjs'
import * as m2 from '../packages/ui-kit/src/plan.mjs'

test('M1 operation policies, commands and risk ratings remain consistent',()=>{
  for(const operation of ['fetch','pull','push','commit','branch','switch','merge','rebase','cherry-pick','stash','stash-pop','reset-soft','reset-hard','revert','recovery','reflog']){
    const step={operation,params:{message:'test',branch:'test',target:'HEAD'}}
    assert.deepEqual(m2.stepCommands(step),m1.stepCommands(step))
    assert.equal(m2.stepRisk(step),m1.stepRisk(step))
    assert.equal(m2.validatePlan([step]),m1.validatePlan([step]))
  }
})
test('commit accepts 16000 Unicode characters and LF, validates options and previews flags',()=>{
  const commit=params=>({operation:'commit',params})
  for(const message of ['摘要\n\n正文','🧶'.repeat(16000)])assert.equal(m2.validatePlan([commit({message})]),'')
  for(const message of ['x'.repeat(16001),'x\u0000y'])assert.ok(m2.validatePlan([commit({message})]))
  assert.ok(m2.validatePlan([commit({message:'msg',amend:'yes'})]))
  assert.deepEqual(m2.stepCommands(commit({stagedOnly:true,amend:true,signoff:true,gpgSign:true,message:'msg'})),[['commit','--amend','--signoff','-S','-m','msg']])
})
