//! Explicit state machine for the compiler pipeline (architectural directive).
//!
//! The functional core is the pure stage transition (`Stage::next`); the imperative shell lives
//! in `main.rs`, which reads files, applies each stage to the AST and prints the result. No stage
//! performs I/O, so the same machine can drive a CLI, a test harness or a future library client.

use crate::optimize::{self, Optimizer};
use crate::syntax::{Block, Program, Stmt};

/// One distinct compiler stage, in execution order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    Parse,
    Analyze,
    LowerFor,
    Inline,
    Fold,
    Algebraic,
    FoldAgain,
    CopyProp,
    Unroll,
    Countdown,
    OddPair,
    CopyPropAgain,
    ShiftUnroll,
    Induction,
    Hoist,
    LoopDuplicate,
    FloatPair,
    Rotate,
    Generate,
    Done,
}

impl Stage {
    /// The pure transition: the next stage, or `Done` when the pipeline is finished.
    pub fn next(self) -> Self {
        match self {
            Self::Parse => Self::Analyze,
            Self::Analyze => Self::LowerFor,
            Self::LowerFor => Self::Inline,
            Self::Inline => Self::Fold,
            Self::Fold => Self::Algebraic,
            Self::Algebraic => Self::FoldAgain,
            Self::FoldAgain => Self::CopyProp,
            Self::CopyProp => Self::Unroll,
            Self::Unroll => Self::Countdown,
            Self::Countdown => Self::OddPair,
            Self::OddPair => Self::CopyPropAgain,
            Self::CopyPropAgain => Self::ShiftUnroll,
            Self::ShiftUnroll => Self::Induction,
            Self::Induction => Self::Hoist,
            Self::Hoist => Self::LoopDuplicate,
            Self::LoopDuplicate => Self::FloatPair,
            Self::FloatPair => Self::Rotate,
            Self::Rotate => Self::Generate,
            Self::Generate | Self::Done => Self::Done,
        }
    }

    pub fn is_terminal(self) -> bool {
        self == Self::Done
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Parse => "parse",
            Self::Analyze => "analyze",
            Self::LowerFor => "lower-for",
            Self::Inline => "inline",
            Self::Fold => "fold",
            Self::Algebraic => "algebraic",
            Self::FoldAgain => "fold-again",
            Self::CopyProp => "copy-prop",
            Self::Unroll => "unroll",
            Self::Countdown => "countdown",
            Self::OddPair => "odd-pair",
            Self::CopyPropAgain => "copy-prop-again",
            Self::Hoist => "hoist",
            Self::ShiftUnroll => "shift-unroll",
            Self::Induction => "induction",
            Self::LoopDuplicate => "loop-duplicate",
            Self::FloatPair => "float-pair",
            Self::Rotate => "rotate",
            Self::Generate => "generate",
            Self::Done => "done",
        }
    }

    /// Apply this stage to the AST. Pure with respect to I/O; mutates only the program.
    /// Apply this stage to the AST. Pure with respect to I/O; mutates only the program.
    /// `changed` says whether the stage changed the program (or may have), so the driver
    /// can skip a follow-up stage that would provably fold nothing new; `folded` carries
    /// the rewrites the stage's own folding performed, so the reported counter measures
    /// the real pipeline instead of a separately simulated pre-pass.
    pub fn apply(&self, program: &mut Program, path: &str, facts: &PipelineFacts) -> StageOutcome {
        match self {
            Self::Parse | Self::Analyze | Self::Done | Self::Generate => {
                let _ = path;
                StageOutcome::unchanged()
            }
            Self::LowerFor => {
                optimize::lower_for_loops_mut(program);
                StageOutcome::changed()
            }
            Self::Inline => StageOutcome::from_change(optimize::apply_pure_inlining(program) > 0),
            Self::Fold | Self::FoldAgain => {
                let mut optimiser = Optimizer::new();
                optimiser.fold_program_mut(program);
                StageOutcome { changed: true, folded: optimiser.folded }
            }
            Self::Algebraic => {
                StageOutcome::from_change(optimize::apply_algebraic_simplification(program) > 0)
            }
            Self::CopyProp | Self::CopyPropAgain => {
                StageOutcome::from_change(optimize::apply_copy_propagation(program) > 0)
            }
            Self::Unroll if !facts.has_while => StageOutcome::unchanged(),
            Self::Unroll => {
                StageOutcome::from_change(optimize::apply_constant_loop_unrolling(program) > 0)
            }
            Self::Countdown if !facts.has_while => StageOutcome::unchanged(),
            Self::Countdown => {
                StageOutcome::from_change(optimize::apply_countdown_latches(program) > 0)
            }
            Self::OddPair if !facts.has_while => StageOutcome::unchanged(),
            Self::OddPair => {
                let first = optimize::apply_odd_pair_fusion(program);
                let mut folded = 0;
                if first > 0 {
                    let mut optimiser = Optimizer::new();
                    optimiser.fold_program_mut(program);
                    folded = optimiser.folded;
                    optimize::apply_odd_pair_fusion(program);
                }
                StageOutcome { changed: first > 0, folded }
            }
            Self::Hoist => {
                StageOutcome::from_change(optimize::apply_loop_invariant_hoisting(program) > 0)
            }
            Self::ShiftUnroll if !facts.has_while => StageOutcome::unchanged(),
            Self::ShiftUnroll => {
                StageOutcome::from_change(optimize::apply_shift_loop_unrolling(program) > 0)
            }
            Self::Induction => {
                StageOutcome::from_change(optimize::apply_induction_strength_reduction(program) > 0)
            }
            Self::LoopDuplicate if !facts.has_while => StageOutcome::unchanged(),
            Self::LoopDuplicate => {
                StageOutcome::from_change(optimize::apply_counted_loop_duplication(program) > 0)
            }
            Self::FloatPair if !facts.has_while => StageOutcome::unchanged(),
            Self::FloatPair => {
                StageOutcome::from_change(optimize::apply_float_pair_rotation(program) > 0)
            }
            Self::Rotate if !facts.has_while => StageOutcome::unchanged(),
            Self::Rotate => {
                StageOutcome::from_change(optimize::apply_bottom_test_rotation(program) > 0)
            }
        }
    }
}

/// Whole-program facts shared by the loop-only stages. Computed once after LowerFor;
/// every later stage only transforms existing loops and cannot introduce one.
pub struct PipelineFacts {
    pub has_while: bool,
}

impl PipelineFacts {
    /// Conservative value for stages that run before the facts are computed.
    pub const UNKNOWN: Self = Self { has_while: true };

    pub fn scan(program: &Program) -> Self {
        fn block(body: &Block) -> bool {
            body.statements.iter().any(|statement| match statement {
                Stmt::While { .. } => true,
                Stmt::If { then_block, else_block, .. } => {
                    block(then_block) || else_block.as_deref().is_some_and(block)
                }
                Stmt::Block(inner) | Stmt::For { body: inner, .. } => block(inner),
                _ => false,
            })
        }
        Self { has_while: program.functions.iter().any(|function| block(&function.body)) }
    }
}

/// What one stage did: whether the program may have changed, and how many rewrites its
/// folding counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StageOutcome {
    pub changed: bool,
    pub folded: usize,
}

impl StageOutcome {
    fn unchanged() -> Self {
        Self { changed: false, folded: 0 }
    }

    fn changed() -> Self {
        Self { changed: true, folded: 0 }
    }

    fn from_change(changed: bool) -> Self {
        Self { changed, folded: 0 }
    }
}

/// The machine itself: a single stage cursor with a pure transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pipeline {
    pub stage: Stage,
    pub folded: usize,
}

impl Pipeline {
    pub fn new() -> Self {
        Self { stage: Stage::Parse, folded: 0 }
    }

    /// Pure transition, leaving the current state unchanged.
    pub fn advance(self) -> Self {
        Self { stage: self.stage.next(), folded: self.folded }
    }

    /// Drive every stage in order.
    ///
    /// `FoldAgain` exists only to catch constants that algebraic simplification exposed.
    /// Folding is idempotent, so when the algebraic stage changed nothing there is no new
    /// material and the second full fold would rewrite the identical tree; the `changed`
    /// flag from `apply` skips that pass instead. `folded` totals the rewrites every
    /// folding stage performed on the real program.
    pub fn run(mut self, program: &mut Program, path: &str) -> Self {
        let mut fold_again_needed = true;
        let mut facts = PipelineFacts::UNKNOWN;
        while !self.stage.is_terminal() {
            if self.stage == Stage::Unroll {
                facts = PipelineFacts::scan(program);
            }
            if self.stage == Stage::FoldAgain && !fold_again_needed {
                self = self.advance();
                continue;
            }
            let outcome = self.stage.apply(program, path, &facts);
            if self.stage == Stage::Algebraic {
                fold_again_needed = outcome.changed;
            }
            self.folded += outcome.folded;
            self = self.advance();
        }
        self
    }
}

impl Default for Pipeline {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_transitions_are_total_and_terminal() {
        let mut stage = Stage::Parse;
        let mut count = 0;
        while !stage.is_terminal() {
            stage = stage.next();
            count += 1;
            // One step per stage; the chain ends at Done.
            assert!(count <= 19);
        }
        assert_eq!(stage, Stage::Done);
        assert_eq!(Stage::Done.next(), Stage::Done);
    }

    #[test]
    fn the_pipeline_advances_without_side_effects() {
        let machine = Pipeline::new();
        let next = machine.advance();
        assert_eq!(machine.stage, Stage::Parse);
        assert_eq!(next.stage, Stage::Analyze);
    }
}
