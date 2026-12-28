//! A resume block is an independent entry point. Temporaries evaluated before
//! a suspension (e.g. the first argument of f(g(), await h())) must come from
//! the frame if another invocation of the resume function can consume them.

use super::*;
use std::collections::HashSet;

#[derive(Default)]
struct Incoming {
    resume: bool,
    predecessors: Vec<BlockId>,
}

fn crosses_suspend(graph: &[Incoming], def: BlockId, usage: BlockId) -> bool {
    if def == usage {
        return false;
    }
    // Walk ordinary edges backwards, stopping at the original definition.
    // If we hit a resume entry first, that definition no longer dominates us.
    let mut pending = vec![usage];
    let mut seen = HashSet::new();
    while let Some(id) = pending.pop() {
        if id == def || !seen.insert(id) {
            continue;
        }
        let node = &graph[id as usize];
        if node.resume {
            return true;
        }
        pending.extend(&node.predecessors);
    }
    false
}

impl FunctionBuilder<'_> {
    pub(super) fn preserve_suspended_values(&mut self) {
        let mut incoming: Vec<_> = (0..self.blocks.len())
            .map(|_| Incoming::default())
            .collect();
        let mut defined = vec![None; self.value_types.len()];
        for block in &self.blocks {
            for instruction in &block.instructions {
                if let Some(value) = instruction.result() {
                    defined[value as usize] = Some(block.id);
                }
            }
            match block.terminator {
                Some(Terminator::Jump(next)) => incoming[next as usize].predecessors.push(block.id),
                Some(Terminator::Branch {
                    then_block,
                    else_block,
                    ..
                }) => {
                    for next in [then_block, else_block] {
                        incoming[next as usize].predecessors.push(block.id);
                    }
                }
                Some(
                    Terminator::AsyncSuspend { resume_block, .. }
                    | Terminator::StreamSuspend { resume_block, .. }
                    | Terminator::StreamYield { resume_block, .. },
                ) => {
                    incoming[resume_block as usize].resume = true;
                }
                _ => {}
            }
        }
        if !incoming.iter().any(|node| node.resume) {
            return;
        }

        let mut slots = HashMap::new();
        let mut reloads = HashMap::new();
        let mut loads = vec![Vec::new(); self.blocks.len()];
        let mut stores = vec![Vec::new(); self.blocks.len()];
        let mut rewrite = |usage: BlockId, operand: &mut ValueId| {
            let value = *operand;
            let Some(def) = defined[value as usize] else {
                return;
            };
            if def == usage {
                return;
            }
            *operand = *reloads.entry((usage, value)).or_insert_with(|| {
                if !crosses_suspend(&incoming, def, usage) {
                    return value;
                }
                let ty = self.value_types[value as usize];
                let local = *slots.entry(value).or_insert_with(|| {
                    let id = self.locals.len() as LocalId;
                    self.locals.push(Local {
                        id,
                        name: format!("__await_v{value}"),
                        ty,
                        mutable: false,
                    });
                    stores[def as usize].push(Instruction::Store { local: id, value });
                    id
                });
                let result = self.value_types.len() as ValueId;
                self.value_types.push(ty);
                loads[usage as usize].push(Instruction::Load { result, local });
                result
            });
        };

        for block in &mut self.blocks {
            for instruction in &mut block.instructions {
                if let Instruction::Phi { incoming, .. } = instruction {
                    for (value, pred) in incoming {
                        rewrite(*pred, value);
                    }
                } else {
                    instruction.visit_inputs_mut(|v| rewrite(block.id, v));
                }
            }
            if let Some(terminator) = &mut block.terminator {
                terminator.visit_inputs_mut(|v| rewrite(block.id, v));
            }
        }
        for block in &mut self.blocks {
            let i = block.id as usize;
            if !loads[i].is_empty() {
                // LLVM requires phi instructions to precede all ordinary loads.
                let start = block
                    .instructions
                    .iter()
                    .take_while(|inst| matches!(inst, Instruction::Phi { .. }))
                    .count();
                block.instructions.splice(start..start, loads[i].drain(..));
            }
            block.instructions.append(&mut stores[i]);
        }
    }
}
